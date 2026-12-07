package app

import (
	"context"
	"log/slog"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workspace"
)

// Host maxima for vendor RPCs (Q-56 A). A caller's shorter deadline wins; a
// longer one is cut to these.
const (
	VendorSpawnLimit     = 35 * time.Second
	VendorCloseLimit     = 30 * time.Second
	VendorInterruptLimit = 12 * time.Second
	VendorUnaryLimit     = 5 * time.Second
	// VendorRequestMaxBytes bounds one vendor RPC request on the wire.
	VendorRequestMaxBytes = 1 << 20
	// VendorInputMaxBytes bounds a Send or Steer request: every attachment of
	// the turn plus headroom for the prompt text and framing. It applies to those
	// two procedures only.
	VendorInputMaxBytes = vendor.MaxAttachmentTotalBytes + 1<<20
)

// Supported vendor names in stage A (F9.5 Claude, F9.7 Codex, F9.8a Antigravity).
const (
	VendorClaude = "claude"
	VendorCodex  = "codex"
	VendorAGY    = "agy"
)

// The host-side identity of a stage-A session: the vendor's default account
// home (F9.10 adds account selection) and the solo assistant role.
const (
	vendorDefaultAccount = "default"
	vendorSessionRole    = "assistant"
)

// VendorCapability is the adapter's declared contract, as the Host API shows it.
type VendorCapability = vendor.Capability

// VendorProfile holds the client-selectable profile values (Q-53 A).
type VendorProfile struct{ Model, Effort, ResumeSessionID, PermissionMode string }

// VendorSessionView is the safe list shape of one session.
type VendorSessionView struct {
	ID            string `json:"session_id"`
	Vendor        string `json:"vendor"`
	State         string `json:"state"`
	WaitingReason string `json:"waiting_reason,omitempty"`
	CreatedAt     string `json:"created_at"`
	UpdatedAt     string `json:"updated_at"`
	// WorkspaceID names the workspace the session is bound to at creation
	// (Q-57), which the app's sidebar groups sessions by (F10.14).
	WorkspaceID string `json:"workspace_id,omitempty"`
	Model       string `json:"model,omitempty"`
	Effort      string `json:"effort,omitempty"`
	// PermissionMode is the mode the vendor reported as in effect, in the
	// vendor's own name (vendor-runtime §7); PendingPermissionMode is a switch
	// the vendor holds for its next turn and is set only on a SetMode answer.
	PermissionMode        string `json:"permission_mode,omitempty"`
	PendingPermissionMode string `json:"pending_permission_mode,omitempty"`
	// AvailablePermissionModes is the allowlisted modes this live session
	// offers when the vendor lists them per session (agy); empty means the whole
	// allowlist of the vendor's capability.
	AvailablePermissionModes []string `json:"available_permission_modes,omitempty"`
	// RootName names the workspace root the session runs in, never a path.
	RootName string `json:"root_name,omitempty"`
	// Title is the one-line title the vendor gave the session; clients show it
	// as plain text and fall back to the vendor and root name when it is empty.
	// It is sealed in the store (INV-09), so it is empty while the vault is locked.
	Title string `json:"title,omitempty"`
	// CloseReason is the reason the host recorded when the session closed
	// (vendor-runtime §10.1); empty until then.
	CloseReason string `json:"close_reason,omitempty"`
	// Resumable is the host's reading of the stored id, the vendor's resume
	// capability and the stop proof; the call still checks everything.
	Resumable bool `json:"resumable,omitempty"`
	// ResumeBlock says why a stopped session cannot resume: no_handle,
	// vendor_cannot or stop_unproved; empty otherwise.
	ResumeBlock string `json:"resume_block,omitempty"`
	// Activity is the live state of the running turn (queued, requesting, a
	// vendor status) and ActivityThinkingTokens its thinking-token count. Both
	// live in memory only and are empty when no turn runs.
	Activity               string `json:"activity,omitempty"`
	ActivityThinkingTokens int64  `json:"activity_thinking_tokens,omitempty"`
	// SubagentParentItemID and SubagentEvents carry the live nested-work tally
	// for a running Task tool call. Both live in memory only.
	SubagentParentItemID string `json:"subagent_parent_item_id,omitempty"`
	SubagentEvents       int    `json:"subagent_events,omitempty"`
}

func (v *VendorSessionView) setActivity(a vendor.Activity) {
	v.Activity, v.ActivityThinkingTokens = a.Name, a.ThinkingTokens
	v.SubagentParentItemID, v.SubagentEvents = a.SubagentParentItemID, a.SubagentEvents
}

// VendorProbeView is one probe result without path or credential material.
type VendorProbeView struct {
	Vendor, Version, Login string
	// Outcome is the check outcome; only CheckOK carries version, login and capability.
	Outcome    string
	Capability VendorCapability
}

// StartVendorSession and ResumeVendorSession name the working directory by
// workspace and root; the host resolves the path (Q-57, F5.6).
type StartVendorSession struct {
	CommandID, Vendor, WorkspaceID, RootName string
	Profile                                  VendorProfile
}

// ResumeVendorSession starts a new process on a stopped (detached or closed)
// session's handle.
type ResumeVendorSession struct {
	CommandID, SessionID, WorkspaceID, RootName string
	Profile                                     VendorProfile
}

// VendorAttachment is one file sent with a prompt.
type VendorAttachment = vendor.Attachment

// VendorInput is one Send or Steer command.
type VendorInput struct {
	CommandID, SessionID, Text string
	// Attachments are the files sent with the prompt: untrusted data the
	// service checks, then inlines (text) or hands to the adapter (images, PDFs).
	Attachments []VendorAttachment
}

// VendorStop is one Interrupt or Close command.
type VendorStop struct{ CommandID, SessionID string }

// VendorService is the Host API boundary of vendor sessions (F9.9c). It
// authorizes local principals, validates every client value before spawn and
// maps internal failures to typed public codes whose messages never carry
// vendor output, prompts or paths.
type VendorService struct {
	sessions         *VendorSessions
	store            *vendorstore.Store
	adapter          vendor.Adapter
	adapters         map[string]vendor.Adapter
	vault            *vault.Service
	workspaces       *workspace.Service
	ids              ids.Generator
	hostEnv          []string
	ops              *vendorOps
	tokens           *sessionTokens
	bridge           vendor.Bridge
	accounts         *vendor.Accounts
	models           *vendorModelsCache
	logger           *slog.Logger
	onSessionResumed func(context.Context, string) error
	// flightMu guards flights, the vendor checks in flight (vendor_check.go).
	flightMu sync.Mutex
	flights  map[string]*checkFlight
}

func (s *VendorService) adapterFor(name string) (vendor.Adapter, error) {
	if s.adapters != nil {
		if ad, ok := s.adapters[name]; ok && ad != nil {
			return ad, nil
		}
	}
	if name == VendorClaude && s.adapter != nil {
		return s.adapter, nil
	}
	return nil, errcode.New(errcode.VendorUnsupported, "the vendor is not supported yet")
}

// Probe reports each requested vendor; an empty list means Claude.
func (s *VendorService) Probe(ctx context.Context, principal string, vendors []string) ([]VendorProbeView, error) {
	if err := authorizeVendor(principal); err != nil {
		return nil, err
	}
	if len(vendors) == 0 {
		vendors = []string{VendorClaude}
	}
	for _, name := range vendors {
		if _, err := s.adapterFor(name); err != nil {
			return nil, err
		}
	}
	checks := s.checkVendors(ctx, vendors)
	out := make([]VendorProbeView, 0, len(checks))
	for i := range checks {
		c := &checks[i]
		view := VendorProbeView{Vendor: c.Vendor, Outcome: c.Outcome}
		if c.Outcome == CheckOK {
			view.Version = c.Probe.Version
			view.Login, view.Capability = string(c.Probe.Login), c.Probe.Capability
		}
		out = append(out, view)
	}
	return out, nil
}

func (s *VendorService) observeLogin(name string, login vendor.LoginState) {
	if s.accounts != nil {
		s.accounts.ObserveLogin(name, login)
	}
}

// startSession validates the vendor, profile and workspace root, then spawns
// a session; Start wraps it with the refusal log.
func (s *VendorService) startSession(ctx context.Context, principal string, cmd *StartVendorSession) (VendorSessionView, error) {
	if err := authorizeVendor(principal); err != nil {
		return VendorSessionView{}, err
	}
	if _, err := s.adapterFor(cmd.Vendor); err != nil {
		return VendorSessionView{}, err
	}
	if err := validateVendorProfileFor(cmd.Vendor, cmd.Profile); err != nil {
		return VendorSessionView{}, err
	}
	canonical := []string{vendorOpStart, cmd.Vendor, cmd.WorkspaceID, cmd.RootName, cmd.Profile.Model, cmd.Profile.Effort, cmd.Profile.ResumeSessionID, cmd.Profile.PermissionMode}
	return s.runForView(ctx, cmd.CommandID, canonical, VendorSpawnLimit, func(opCtx context.Context) (VendorSessionView, error) {
		spec, root, err := s.spawnSpec(opCtx, cmd.WorkspaceID, cmd.RootName, cmd.Profile)
		if err != nil {
			return VendorSessionView{}, err
		}
		if spec.SessionID, err = s.ids.NewID(); err != nil {
			return VendorSessionView{}, errcode.Wrap(errcode.Internal, "allocate a vendor session identity", err)
		}
		info := &vendorstore.Session{
			ID: spec.SessionID, Vendor: cmd.Vendor, AccountID: vendorDefaultAccount, Role: vendorSessionRole,
			WorkspaceID: cmd.WorkspaceID, WorkspaceRoot: root,
		}
		if err := s.spawn(spec, info, func() error { return s.sessions.Start(opCtx, info, spec) }); err != nil {
			return VendorSessionView{}, publicVendorError(err)
		}
		return s.view(opCtx, spec.SessionID)
	})
}

// resumeSession attaches a new process to a stopped session's stored handle;
// Resume wraps it with the refusal log.
func (s *VendorService) resumeSession(ctx context.Context, principal string, cmd *ResumeVendorSession) (VendorSessionView, error) {
	if err := authorizeVendor(principal); err != nil {
		return VendorSessionView{}, err
	}
	if cmd.Profile.ResumeSessionID != "" {
		return VendorSessionView{}, errcode.New(errcode.VendorInvalidProfile, "resume uses the session's stored handle")
	}
	if err := validateVendorProfile(cmd.Profile); err != nil {
		return VendorSessionView{}, err
	}
	canonical := []string{vendorOpResume, cmd.SessionID, cmd.WorkspaceID, cmd.RootName, cmd.Profile.Model, cmd.Profile.Effort}
	return s.runForView(ctx, cmd.CommandID, canonical, VendorSpawnLimit, func(opCtx context.Context) (VendorSessionView, error) {
		info, err := s.boundWorkspace(opCtx, cmd)
		if err != nil {
			return VendorSessionView{}, err
		}
		if s.sessions.actor(cmd.SessionID) != nil {
			return VendorSessionView{}, errcode.New(errcode.VendorSessionState, "vendor session operation failed")
		}
		if refusal := s.sessions.resumeRefusal(opCtx, &info); refusal != nil {
			return VendorSessionView{}, refusal
		}
		spec, _, err := s.spawnSpec(opCtx, info.WorkspaceID, info.WorkspaceRoot, cmd.Profile)
		if err != nil {
			return VendorSessionView{}, resumeCwdError(err)
		}
		spec.SessionID = cmd.SessionID
		s.applyAccountHome(&info, spec)
		if err := s.spawn(spec, &info, func() error { return s.sessions.Resume(opCtx, cmd.SessionID, spec) }); err != nil {
			return VendorSessionView{}, publicVendorError(err)
		}
		s.notifySessionResumed(opCtx, cmd.SessionID)
		return s.view(opCtx, cmd.SessionID)
	})
}

// spawn mints a pending session token (host-api §7) for the session record
// info, hands it to the process through the spec, and promotes it only after
// start succeeds. The binding carries the record's vendor and workspace
// (FUG-194): the vendor process runs its MCP handshake — its first
// tools/list and initialize — while start is still waiting, before
// commandCreate commits the row. On any failure only the token this call
// minted is discarded, leaving any existing live session's token untouched.
func (s *VendorService) spawn(spec *vendor.StartSpec, info *vendorstore.Session, start func() error) error {
	if isTeamSubTaskRole(info.Role) && spec.CPUWeight == 0 {
		spec.CPUWeight = teamTaskCPUWeight
	}
	token, binding, err := s.tokens.mintPending(info)
	if err != nil {
		return err
	}
	spec.SessionToken = token
	if err := start(); err != nil {
		s.tokens.discard(binding)
		return err
	}
	if actor := s.sessions.actor(spec.SessionID); actor != nil {
		select {
		case <-actor.done:
			s.tokens.discard(binding)
			return nil
		default:
		}
	}
	s.tokens.commit(binding)
	return nil
}

// boundWorkspace returns the record of the session, whose workspace root is
// the one it was created in. A session never moves: a client that names
// another workspace or root is refused before anything spawns.
func (s *VendorService) boundWorkspace(ctx context.Context, cmd *ResumeVendorSession) (vendorstore.Session, error) {
	info, err := s.store.Snapshot(ctx, cmd.SessionID)
	if err != nil {
		return vendorstore.Session{}, publicVendorError(err)
	}
	mismatch := info.WorkspaceID == "" ||
		(cmd.WorkspaceID != "" && cmd.WorkspaceID != info.WorkspaceID) ||
		(cmd.RootName != "" && cmd.RootName != info.WorkspaceRoot)
	if mismatch {
		return vendorstore.Session{}, errcode.New(errcode.VendorWorkspaceMismatch, "the session is bound to the workspace root it was created in")
	}
	return info, nil
}

// Send starts a turn. A /fugue: input, leading whitespace ignored, is
// rejected before vendor dispatch: stage A registers no host command (Q-54 A).
func (s *VendorService) Send(ctx context.Context, principal string, cmd VendorInput) error {
	return s.input(ctx, principal, vendorOpSend, cmd, s.sessions.Send)
}

// Steer adds input to the running turn under the same /fugue: rule.
func (s *VendorService) Steer(ctx context.Context, principal string, cmd VendorInput) error {
	return s.input(ctx, principal, vendorOpSteer, cmd, s.sessions.Steer)
}

// input funnels Send and Steer and logs every refused delivery with its
// error_code (FUG-192); the prompt and its attachments never reach the log.
func (s *VendorService) input(ctx context.Context, principal, kind string, cmd VendorInput,
	deliver func(context.Context, string, vendor.Input) error,
) error {
	err := s.deliverInput(ctx, principal, kind, cmd, deliver)
	s.logRefusal(ctx, kind, "", "", cmd.SessionID, err)
	return err
}

func (s *VendorService) deliverInput(ctx context.Context, principal, kind string, cmd VendorInput,
	deliver func(context.Context, string, vendor.Input) error,
) error {
	if err := authorizeVendor(principal); err != nil {
		return err
	}
	if commandErr := fugueCommandError(cmd.Text); commandErr != nil {
		return commandErr
	}
	if attErr := vendor.CheckAttachments(cmd.Attachments); attErr != nil {
		return errcode.Wrap(errcode.CodeOf(attErr), "check attachments", attErr)
	}
	input := vendor.Input{
		Text:        cmd.Text + vendor.InlineText(cmd.Attachments),
		Origin:      vendor.OriginUser,
		Attachments: vendor.NativeAttachments(cmd.Attachments),
	}
	_, err := s.runForView(ctx, cmd.CommandID, []string{kind, cmd.SessionID, cmd.Text}, VendorUnaryLimit, func(opCtx context.Context) (VendorSessionView, error) {
		if err := s.requireUnlocked(); err != nil {
			return VendorSessionView{}, err
		}
		return VendorSessionView{}, publicVendorError(deliver(opCtx, cmd.SessionID, input))
	})
	return err
}

// Interrupt asks the running turn to stop; done reports that the request was
// delivered, and the turn's end is published on the session topics.
func (s *VendorService) Interrupt(ctx context.Context, principal string, cmd VendorStop) (bool, error) {
	if err := authorizeVendor(principal); err != nil {
		return false, err
	}
	ctx, cancel := context.WithTimeout(ctx, VendorInterruptLimit)
	defer cancel()
	_, done, err := s.ops.run(ctx, cmd.CommandID, []string{"interrupt", cmd.SessionID}, VendorInterruptLimit, func(opCtx context.Context) (VendorSessionView, error) {
		return VendorSessionView{}, publicVendorError(s.sessions.Interrupt(opCtx, cmd.SessionID))
	})
	return done, err
}

// Close stops a session; done=false means the stop order is still running.
func (s *VendorService) Close(ctx context.Context, principal string, cmd VendorStop) (bool, error) {
	if err := authorizeVendor(principal); err != nil {
		return false, err
	}
	ctx, cancel := context.WithTimeout(ctx, VendorCloseLimit)
	defer cancel()
	_, done, err := s.ops.run(ctx, cmd.CommandID, []string{"close", cmd.SessionID}, VendorCloseLimit, func(opCtx context.Context) (VendorSessionView, error) {
		return VendorSessionView{}, publicVendorError(s.sessions.Close(opCtx, cmd.SessionID, vendor.CloseUserRequest))
	})
	return done, err
}

// List returns every session and the vendor-sessions sequence of the list.
func (s *VendorService) List(ctx context.Context, principal string) ([]VendorSessionView, EventSeq, error) {
	if err := authorizeVendor(principal); err != nil {
		return nil, 0, err
	}
	ctx, cancel := context.WithTimeout(ctx, VendorUnaryLimit)
	defer cancel()
	sessions, last, err := s.store.SessionList(ctx)
	if err != nil {
		return nil, 0, publicVendorError(err)
	}
	seq, err := storeSeq(last)
	if err != nil {
		return nil, 0, err
	}
	out := make([]VendorSessionView, 0, len(sessions))
	for i := range sessions {
		out = append(out, s.enrichSessionView(ctx, &sessions[i]))
	}
	return out, seq, nil
}

// runForView waits at most limit for the deduplicated operation. A caller
// that stops waiting gets deadline_exceeded and may retry with the same
// command_id to attach to the still-running operation.
func (s *VendorService) runForView(ctx context.Context, commandID string, canonical []string, limit time.Duration,
	fn func(context.Context) (VendorSessionView, error),
) (VendorSessionView, error) {
	ctx, cancel := context.WithTimeout(ctx, limit)
	defer cancel()
	view, done, err := s.ops.run(ctx, commandID, canonical, limit, fn)
	if err != nil {
		return VendorSessionView{}, err
	}
	if !done {
		return VendorSessionView{}, errcode.New(errcode.DeadlineExceeded, "the vendor operation is still running; retry with the same command_id")
	}
	return view, nil
}

// spawnSpec resolves the working directory and returns the spec with the
// resolved root name, which the session records.
func (s *VendorService) spawnSpec(ctx context.Context, workspaceID, rootName string, profile VendorProfile) (*vendor.StartSpec, string, error) {
	if err := s.requireUnlocked(); err != nil {
		return nil, "", err
	}
	// The workspace re-validates the root on every load, so the Q-57
	// rejections (filesystem root, data directory, Fugue home) hold for the
	// resolved directory too.
	cwd, err := s.workspaces.SelectSessionCwd(ctx, workspaceID, rootName)
	if err != nil {
		return nil, "", publicWorkspaceError(err)
	}
	if rootName == "" {
		// SelectSessionCwd accepted an empty name, so there is exactly one root.
		ws, getErr := s.workspaces.GetWorkspace(ctx, workspaceID)
		if getErr != nil || len(ws.Roots) != 1 {
			return nil, "", errcode.New(errcode.WorkspaceRootInvalid, "the workspace root could not be resolved")
		}
		rootName = ws.Roots[0].Name
	}
	return &vendor.StartSpec{
		Cwd: cwd, HostEnv: s.hostEnv, Model: profile.Model, Effort: profile.Effort, ResumeSessionID: profile.ResumeSessionID,
		PermissionMode: profile.PermissionMode, Bridge: s.bridge,
	}, rootName, nil
}

func isTeamSubTaskRole(role string) bool {
	return role == string(vendorstore.RoleTeamManager) || role == string(vendorstore.RoleMember)
}

func (s *VendorService) requireUnlocked() error {
	if s.vault.Snapshot().State != vault.StateUnlocked {
		return errcode.New(errcode.VendorVaultLocked, "the vault is locked")
	}
	return nil
}

func (s *VendorService) view(ctx context.Context, sessionID string) (VendorSessionView, error) {
	info, err := s.store.Snapshot(ctx, sessionID)
	if err != nil {
		return VendorSessionView{}, publicVendorError(err)
	}
	return s.enrichSessionView(ctx, &info), nil
}

func authorizeVendor(principal string) error {
	if !IsLocalPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only local principals may use vendor sessions")
	}
	return nil
}
