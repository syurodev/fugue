package app

import (
	"context"
	"errors"
	"log/slog"
	"path/filepath"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/ocr"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/snapshot"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/agy"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendoradapter/codex"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workitems"
)

// initVendor composes the vendor runtime on the host store: the vault (locked
// on every start; its unlock RPC arrives with F10.5), the vendor store, the
// transcript read model, the Claude adapter, the session actors and the
// vendor-sessions topic. ctx bounds the setup reads; base is the host's
// lifetime context, captured in closures and never stored.
//
// Vendor-session recovery runs here, before StartHost returns and therefore
// before the Host API accepts its first client (vendor-runtime §11): unfinished
// sessions come back detached, open turns turn unknown, and the leftover
// process trees of the previous incarnation are reaped. No session is
// respawned and no turn is replayed; a client brings a detached session back
// through Resume.
func initVendor(ctx, base context.Context, hp *HostProcess, store *storage.Store, deps *HostDeps) error {
	v, vaultSvc, err := newHostVault(ctx, hp, store, deps)
	if err != nil {
		return err
	}
	vs, err := vendorstore.New(ctx, store.DB(), v, deps.Clock, nil)
	if err != nil {
		vaultSvc.Close()
		return errcode.Wrap(errcode.Internal, "open the vendor store", err)
	}
	if _, recErr := vs.RecoverTeams(ctx); recErr != nil {
		return errors.Join(errcode.Wrap(errcode.Internal, "recover team tasks", recErr), vs.Close())
	}
	identities, recErr := vs.Recover(ctx)
	if recErr != nil {
		return errors.Join(errcode.Wrap(errcode.Internal, "recover vendor sessions", recErr), vs.Close())
	}
	reapLeftoverVendorProcesses(ctx, vs, identities, deps)
	wiObs, prRefresher, err := initWorkItemsSubsystem(base, hp, store, vs, v, deps)
	if err != nil {
		return errors.Join(err, vs.Close())
	}
	transcripts, err := initTranscriptsAndSecrets(base, hp, store, vs, v, deps, wiObs)
	if err != nil {
		return errors.Join(err, prRefresher.Stop(), wiObs.Stop(), vs.Close())
	}
	hp.rt.workitemsService.SetTranscripts(transcripts)
	sessions, err := composeVendorSessions(ctx, base, hp, vs, transcripts, v, deps)
	if err != nil {
		return errors.Join(err, prRefresher.Stop(), wiObs.Stop(), transcripts.Close(), vs.Close())
	}
	hp.vault = v
	hp.vaultRef.Store(v)
	unregisterVaultGuard := registerVendorVaultGuard(hp, v)
	hp.rt.transcripts = transcripts
	hp.vendorStore = vs
	hp.wireVendorShutdown(base, vendorShutdown{
		vaultSvc: vaultSvc, unregisterVaultGuard: unregisterVaultGuard, sessions: sessions,
		prRefresher: prRefresher, wiObs: wiObs, transcripts: transcripts, vs: vs,
	})
	return nil
}

func initWorkItemsSubsystem(
	base context.Context,
	hp *HostProcess,
	store *storage.Store,
	vs *vendorstore.Store,
	v *vault.Service,
	deps *HostDeps,
) (*workItemsObserver, *workItemsPRRefresher, error) {
	if werr := initWorkItems(hp, store, v, deps); werr != nil {
		return nil, nil, werr
	}
	wiObs := newWorkItemsObserver(base, hp.rt.workitems, hp.rt.workspaces, vs, v)
	ghEnv := process.FilterEnv(deps.VendorHostEnv, workitems.GHEnvAllowlist(), nil, nil)
	ghRunner := workitems.NewExecGHRunner(deps.GHBinary, ghEnv, deps.GHTimeout)
	prRefresher := newWorkItemsPRRefresher(base, hp.rt.workitems, hp.rt.workspaces, deps.Clock, workitems.NewGHPRReader(ghRunner), wiObs)
	hp.rt.workitemsService.SetPRRefresher(prRefresher)
	return wiObs, prRefresher, nil
}

func registerVendorVaultGuard(hp *HostProcess, v *vault.Service) func() {
	if hp.rt.interactions == nil {
		return nil
	}
	owner := hp.rt.interactions.owner
	return v.RegisterLockGuard(func(snap vault.Snapshot) {
		hp.onVaultLockState(owner, snap)
	})
}

func initTranscriptsAndSecrets(
	base context.Context,
	hp *HostProcess,
	store *storage.Store,
	vs *vendorstore.Store,
	v *vault.Service,
	deps *HostDeps,
	wiObs WorkItemObserver,
) (*Transcripts, error) {
	secStore := secretstore.New(store.DB(), v, deps.Clock, deps.IDs)
	secSvc, err := NewSecretService(secStore, hp.rt.hub, deps.Clock)
	if err != nil {
		return nil, err
	}
	hp.rt.secretService = secSvc
	transcripts, err := NewTranscripts(base, TranscriptDeps{
		Store:            vs,
		Hub:              hp.rt.hub,
		Vault:            v,
		Clock:            deps.Clock,
		KnownValues:      secStore.KnownValues,
		WorkItemObserver: wiObs,
		Logger:           slog.Default(),
	})
	if err != nil {
		return nil, err
	}
	secSvc.SetOnMutate(transcripts.RefreshRedactor)
	transcripts.SetToolCallObserver(hp.toolCallObserver())
	transcripts.SetUsageObserver(hp.usageObserver())
	if hp.rt.interactions != nil {
		hp.rt.interactions.SetSecretSupport(secSvc, transcripts)
	}
	usage := &sshUsageRelay{}
	sshSvc, err := newSSHConfigService(store, v, secSvc, deps, hp.rt.goTask, usage, hp.rt.hub)
	if err != nil {
		return nil, errors.Join(err, transcripts.Close())
	}
	hp.rt.sshService = sshSvc
	dbSvc, err := newDatabaseService(store, v, secSvc, sshSvc, deps, hp.rt.goTask, transcripts.RedactString)
	if err != nil {
		sshSvc.Close()
		return nil, errors.Join(err, transcripts.Close())
	}
	hp.rt.databaseService = dbSvc
	usage.set(dbSvc)
	return transcripts, initAPIClient(hp, store, dbSvc, sshSvc, transcripts, v, secSvc, deps)
}

// newHostVault opens the host vault and the Host API vault service over it;
// the service is published on hp before any later step can fail, so the
// caller's error paths own closing it.
func newHostVault(ctx context.Context, hp *HostProcess, store *storage.Store, deps *HostDeps) (*vault.Service, *VaultService, error) {
	v, err := vault.NewService(ctx, vault.NewSQLKeyringStore(store.DB()), deps.IDs)
	if err != nil {
		return nil, nil, errcode.Wrap(errcode.Internal, "create the host vault", err)
	}
	vaultSvc, err := newVaultService(v, hp.rt.hub, deps.Clock)
	if err != nil {
		return nil, nil, errcode.Wrap(errcode.Internal, "create the host vault service", err)
	}
	hp.rt.vaultService = vaultSvc
	return v, vaultSvc, nil
}

func composeVendorSessions(ctx, base context.Context, hp *HostProcess, vs *vendorstore.Store, transcripts *Transcripts, v *vault.Service, deps *HostDeps) (*VendorSessions, error) {
	if err := transcripts.RegisterStoredSessions(ctx); err != nil {
		return nil, err
	}
	adapter, adapters := buildVendorAdapters(deps)
	accounts := vendor.NewAccounts(deps.Clock, []vendor.AccountVendor{
		{Name: VendorClaude, DirectQuota: true}, {Name: VendorCodex, DirectQuota: true}, {Name: VendorAGY, DirectQuota: true},
	})
	tokens := newSessionTokens(deps.Random)
	endSession := newSessionEndedHook(hp, tokens)
	transcripts.onPurge = endSession
	hp.vendorAdapter = adapter
	sessions, err := composeVendorSessionManager(ctx, base, hp, vs, transcripts, v, adapter, adapters, accounts, deps, endSession)
	if err != nil {
		return nil, err
	}
	if tiers, tierErr := sessions.schedulerTiers(ctx); tierErr == nil {
		slog.InfoContext(ctx, "scheduler tiers initialized",
			"max_sessions", tiers.MachineWide,
			"per_account_sessions", tiers.PerAccount,
			"heavy_commands", tiers.HeavyCommands,
		)
	}
	wireTeamServices(ctx, hp, vs, sessions, transcripts, v, tokens, deps)
	hp.rt.vendors = &VendorService{
		sessions: sessions, store: vs, adapter: adapter, adapters: adapters, vault: v, workspaces: hp.rt.workspaces.domain,
		ids: deps.IDs, hostEnv: deps.VendorHostEnv, ops: newVendorOps(deps.vendorDeadlineClock(), hp.rt.goTask),
		tokens: tokens, bridge: bridgeWithPreApproved(deps.Bridge, hp.rt.sessionTools), accounts: accounts,
		models: newVendorModelsCache(deps.Clock, hp.rt.goTask), git: locateTeamGit(ctx, deps), goTask: hp.rt.goTask,
	}
	hp.wireTeamDispatch(ctx, base, vs, sessions, accounts, v, deps)
	hp.rt.accountsService, err = newAccountsService(accounts, hp.rt.vendors, hp.rt.hub, accountsServiceDeps{
		Clock: deps.Clock, IDs: deps.IDs, GoTask: hp.rt.goTask,
		OnQuotaReopen: func() { hp.dispatchAllAsync() },
	})
	if err != nil {
		return nil, err
	}
	// The proposal card's account line reads the accounts service (F11.2b
	// moved it here from F11.2a).
	hp.rt.teamProposals.SetAccounts(hp.rt.accountsService)
	hp.rt.tasksService.SetAccounts(hp.rt.accountsService)
	return sessions, nil
}

func newSessionEndedHook(hp *HostProcess, tokens *sessionTokens) func(string) {
	// A session's token, tombstones and relayed interactions die with its actor, with a purge and with the host.
	return func(sessionID string) {
		tokens.revoke(sessionID)
		if hp.rt.sessionTools != nil {
			hp.rt.sessionTools.endSession(sessionID)
		}
		if hp.rt.interactions != nil && hp.rt.interactions.owner != nil {
			hp.rt.interactions.owner.ResetSession(sessionID)
		}
		hp.cancelTeamProposalOnEnd(sessionID)
	}
}

func composeVendorSessionManager(
	ctx, base context.Context,
	hp *HostProcess,
	vs *vendorstore.Store,
	transcripts *Transcripts,
	v *vault.Service,
	adapter vendor.Adapter,
	adapters map[string]vendor.Adapter,
	accounts *vendor.Accounts,
	deps *HostDeps,
	endSession func(string),
) (*VendorSessions, error) {
	topic, err := newVendorSessionsTopic(ctx, vs, hp.rt.hub)
	if err != nil {
		return nil, err
	}
	sessionEndSettled := func(sessionID string) <-chan struct{} {
		if hp.rt.teamProposals == nil {
			return nil
		}
		return hp.rt.teamProposals.SessionEndSettled(sessionID)
	}
	hostCfgReader := globalHostConfigReader(hp.rt.workspaces)
	vendorTrace := false
	if hostCfg, cfgErr := hostCfgReader(ctx); cfgErr == nil {
		vendorTrace = hostCfg.VendorTrace
	}
	if vendorTrace {
		traceDir := filepath.Join(deps.DataDir, "logs", vendorTraceDirName)
		slog.WarnContext(ctx, "vendor trace is on; raw vendor I/O is written to "+traceDir+"; for testing only")
	}
	sessions, err := NewVendorSessions(base, &VendorSessionDeps{
		Store: topicNotifyingStore{Store: vs, topic: topic}, Transcripts: transcripts,
		Adapter: adapter, Adapters: adapters, Accounts: accounts,
		HostResources: hp.rt.hostResources, HostConfig: hostCfgReader,
		DataDir:     deps.DataDir,
		VendorTrace: vendorTrace,
		TeamsConfig: globalOrWorkspaceTeamsConfigReader(hp.rt.workspaces),
		HasPendingApproval: func(sessionID string) bool {
			return hp.rt.interactions != nil && hp.rt.interactions.owner.HasPendingForSession(sessionID)
		},
		Vault: v, Clock: deps.Clock, IDs: deps.IDs, Logger: slog.Default(), OnSessionEnded: endSession, SessionEndSettled: sessionEndSettled,
		TurnSnapshots:              newEngineTurnSnapshots(deps.DataDir, turnSnapshotGit(ctx, deps), snapshot.DefaultLimits(), deps.Clock, deps.IDs),
		TestDelaySpawnRegistration: deps.TestDelaySpawnRegistration,
		TestOnWaitInflightSpawn:    deps.TestOnWaitInflightSpawn,
		CrashPoint:                 deps.Config.CrashPoint,
	})
	if err != nil {
		return nil, err
	}
	topic.bind(sessions)
	return sessions, nil
}

func wireTeamServices(
	ctx context.Context,
	hp *HostProcess,
	vs *vendorstore.Store,
	sessions *VendorSessions, transcripts *Transcripts,
	v *vault.Service,
	tokens *sessionTokens,
	deps *HostDeps,
) {
	hp.rt.teamProposals = newTeamProposalService(vs, sessions, hp.rt.workspaces.domain, hp.rt.interactions, nopUsageHistory{}, deps.IDs, tokens.liveSession)
	hp.rt.teamProposals.SetCrashPoint(deps.Config.CrashPoint)
	// The interaction service consumes the answers of the team proposal, amend,
	// and task-question cards; wiring happens before any client can answer.
	hp.rt.interactions.SetTeamCardResolver(hp.rt.teamProposals)
	teamGit := locateTeamGit(ctx, deps)
	ocrProbe := ocr.Probe(ctx, deps.OCRBinary, deps.VendorHostEnv, vendor.DefaultProbeTimeout)
	gate := deps.TeamResultGate
	if gate == nil {
		gate = newHostResultGate(vs, teamGit, deps.DataDir, hp.rt.workspaces.domain, hp.rt.interactions, hp.rt.tags, hp.rt.heavy, sessions, hp.rt.vendors, ocrProbe, deps.IDs)
	}
	hp.rt.teamTasks = newTeamTaskService(vs, vendorTaskSessions{svc: &VendorService{sessions: sessions, store: vs}}, hp.rt.workspaces.domain, teamGit, deps.DataDir, deps.IDs, v, gate)
	hp.rt.teamTasks.SetCrashPoint(deps.Config.CrashPoint)
	hp.rt.teamTasks.SetInteractions(hp.rt.interactions)
	hp.rt.interactions.SetTaskQuestionResolver(hp.rt.teamTasks)
	hp.rt.interactions.SetTeamFinalReviewResolver(hp.rt.teamTasks)
	// F11.10b: the team channel topics and the tasks service share the store
	// and the sessions port with the team services. The topics register at
	// startup (ended teams included — their channel stays readable) and on
	// team creation; the store's post-commit observer publishes each line.
	topics := newTeamChannelTopics(vs, hp.rt.hub, v)
	topics.RegisterStoredTeams(ctx)
	vs.SetTeamAppendedObserver(topics.Observe)
	hp.rt.teamChannels = topics
	hp.rt.teamUsage = newTeamUsagePulse(vs, hp.rt.hub, deps.Clock)
	hp.rt.goTask("team.usage-pulse", hp.rt.teamUsage.run)
	hp.rt.teamProposals.SetTeamChannels(topics)
	hp.rt.tasksService = NewTasksService(vs, vendorTaskSessions{svc: &VendorService{sessions: sessions, store: vs}}, v, deps.Clock, deps.IDs)
	hp.rt.tasksService.SetWorktreePruner(hp.rt.workspaces.domain, teamGit, deps.DataDir)
	hp.rt.tasksService.SetTeamServices(hp.rt.teamTasks, hp.rt.interactions)
	hp.wireTeamWorkItemLinks()
	hp.rt.interactions.SetTeamApprovalObserver(func(ev interaction.LifecycleEvent) {
		hp.rt.goTask("team.approval-line", func(lineCtx context.Context) error {
			hp.rt.teamTasks.ObserveApproval(lineCtx, ev)
			return nil
		})
	})
	tools := append(slices.Clone(deps.TestFugueTools), teamProposeTool(hp.rt.teamProposals), teamAmendTool(hp.rt.teamProposals))
	tools = append(append(tools, teamTaskTools(hp.rt.teamTasks)...), hp.databaseAgentToolSet(vs, deps)...)
	if hp.rt.memory != nil {
		tools = append(tools, memoryTools(hp.rt.memory, vs, deps.Random)...)
	}
	if ui, uiErr := hp.newUIActionsService(&uiActionsDeps{records: vs, hub: hp.rt.hub, vault: v, transcripts: transcripts, clock: deps.Clock, ids: deps.IDs}); uiErr != nil {
		slog.Error("the ui actions tools are unavailable", "err", uiErr.Error())
	} else {
		tools = append(tools, uiTools(ui.svc, func(ctx context.Context, id string) (vendorstore.TeamRole, error) {
			return sessionTeamRole(ctx, vs, id)
		})...)
	}
	hp.rt.sessionTools = newSessionToolService(tokens, tools, vs, hp.rt.interactions, hp.rt.tags, deps.IDs, sessions)
	hp.rt.sessionTools.setMemory(hp.rt.memory, deps.Random)
	sessions.SetRelay(hp.rt.sessionTools)
}

func buildVendorAdapters(deps *HostDeps) (*claude.Adapter, map[string]vendor.Adapter) {
	// One systemd probe per owner (the vendor runtime), never per spawn:
	// the probe caches its capability check, so every session of this host
	// reuses the answer (F9.2b review note).
	systemdProbe := process.NewSystemdProbe()
	xdgDir := rawXDGRuntimeDir(deps.VendorHostEnv)

	claudeOpts := []claude.Option{
		claude.WithClock(deps.Clock),
		claude.WithIDs(deps.IDs),
		claude.WithSystemdProbe(systemdProbe),
	}
	if deps.VendorBinary != "" {
		claudeOpts = append(claudeOpts, claude.WithBinary(deps.VendorBinary))
	}
	if xdgDir != "" {
		claudeOpts = append(claudeOpts, claude.WithXDGRuntimeDir(xdgDir))
	}
	// Model listings (FUG-125) run in a neutral directory under the data dir,
	// never in a workspace: no project .mcp.json or CLAUDE.md is read.
	listingDir := filepath.Join(deps.DataDir, "vendor-listing")
	claudeOpts = append(claudeOpts, claude.WithListingDir(listingDir))
	claudeAdapter := claude.NewAdapter(deps.VendorHostEnv, claudeOpts...)

	codexOpts := []codex.Option{
		codex.WithClock(deps.Clock),
		codex.WithIDs(deps.IDs),
		codex.WithSystemdProbe(systemdProbe),
	}
	codexBin := deps.CodexBinary
	if codexBin == "" {
		codexBin = deps.VendorBinary
	}
	if codexBin != "" {
		codexOpts = append(codexOpts, codex.WithBinary(codexBin))
	}
	if xdgDir != "" {
		codexOpts = append(codexOpts, codex.WithXDGRuntimeDir(xdgDir))
	}
	codexOpts = append(codexOpts, codex.WithListingDir(listingDir))
	codexAdapter := codex.NewAdapter(deps.VendorHostEnv, codexOpts...)
	agyAdapter := buildAgyAdapter(deps, systemdProbe, xdgDir, listingDir)

	return claudeAdapter, map[string]vendor.Adapter{
		VendorClaude: claudeAdapter,
		VendorCodex:  codexAdapter,
		VendorAGY:    agyAdapter,
	}
}

func buildAgyAdapter(deps *HostDeps, systemdProbe *process.SystemdProbe, xdgDir, listingDir string) *agy.Adapter {
	opts := []agy.Option{
		agy.WithClock(deps.Clock),
		agy.WithIDs(deps.IDs),
		agy.WithSystemdProbe(systemdProbe),
		agy.WithListingDir(listingDir),
	}
	bin := deps.AgyBinary
	if bin == "" {
		bin = deps.VendorBinary
	}
	if bin != "" {
		opts = append(opts, agy.WithBinary(bin))
	}
	if xdgDir != "" {
		opts = append(opts, agy.WithXDGRuntimeDir(xdgDir))
	}
	if deps.Config.HostVersion != "" {
		opts = append(opts, agy.WithClientVersion(deps.Config.HostVersion))
	}
	return agy.NewAdapter(deps.VendorHostEnv, opts...)
}

// reapLeftoverVendorProcesses kills the process trees the previous host
// incarnation recorded (vendor-runtime §11): the store verified their identity
// when it read them, and Reap verifies the start token again before it signals
// anything, so a recycled PID is never killed. A leftover that cannot be
// reaped is logged and left for the session's close or resume paths; startup
// never fails for it.
// rawXDGRuntimeDir reads XDG_RUNTIME_DIR straight out of the injected host
// environment snapshot, without config's absolute-path fallbacks.
func rawXDGRuntimeDir(env []string) string {
	for _, entry := range env {
		if value, ok := strings.CutPrefix(entry, config.EnvRuntimeDir+"="); ok {
			return value
		}
	}
	return ""
}

// Vault returns the host's vault. Clients cannot unlock it before F10.5; the
// composition root and tests hold it.
func (hp *HostProcess) Vault() *vault.Service { return hp.vault }

// VaultService returns the host vault service the Host API serves.
func (rt *HostRuntime) VaultService() (*VaultService, error) {
	if rt.vaultService == nil {
		return nil, errcode.New(errcode.Unavailable, "the vault service is unavailable")
	}
	return rt.vaultService, nil
}

// VendorService returns the vendor session service the Host API serves.
func (rt *HostRuntime) VendorService() (*VendorService, error) {
	if rt.vendors == nil {
		return nil, errcode.New(errcode.Unavailable, "the vendor service is unavailable")
	}
	return rt.vendors, nil
}

// AccountsService returns the vendor accounts service the Host API serves.
func (rt *HostRuntime) AccountsService() (*AccountsService, error) {
	if rt.accountsService == nil {
		return nil, errcode.New(errcode.Unavailable, "the accounts service is unavailable")
	}
	return rt.accountsService, nil
}

// TranscriptService returns the composed transcript read model.
func (rt *HostRuntime) TranscriptService() (*Transcripts, error) {
	if rt.transcripts == nil {
		return nil, errcode.New(errcode.Unavailable, "the transcript service is unavailable")
	}
	return rt.transcripts, nil
}

// cancelTeamProposalOnEnd cancels the session's pending proposal when its
// session ends (Q-104). The cancel runs off the close path on its own
// goroutine, on the host's base context so a shutdown stops it: a stopped
// cancel leaves the proposal pending, the fail-closed side. endSession fires
// inside requestClose while the actor and the close sequence still write, and
// the single SQLite connection serializes writers; the session's actor holds
// its final close writes until the cancel settles (SessionEndSettled),
// because the store refuses the item flip once the session row is closed.
func (hp *HostProcess) cancelTeamProposalOnEnd(sessionID string) {
	if hp.rt.teamProposals == nil {
		return
	}
	settled := hp.rt.teamProposals.BeginSessionEnd(sessionID)
	hp.rt.goTask("team-cancel-"+sessionID, func(taskCtx context.Context) error {
		defer settled()
		if cancelErr := hp.rt.teamProposals.CancelForSession(taskCtx, sessionID); cancelErr != nil && taskCtx.Err() == nil {
			slog.WarnContext(taskCtx, "cancelling the pending team proposal failed",
				"session_id", sessionID, "error_code", string(errcode.CodeOf(cancelErr)))
		}
		return nil
	})
}
