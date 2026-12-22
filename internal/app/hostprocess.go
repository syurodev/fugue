package app

import (
	"context"
	"errors"
	"os"
	"slices"
	"strconv"
	"sync"
	"sync/atomic"

	"github.com/syurodev/fugue/internal/appstate"
	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/environments"
	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workspace"
)

// drainTaskName names the supervised task that runs the drain; the host's close
// must not wait for it from inside it.
const drainTaskName = "app.host-drain"

// HostProcess is a running host: the store that owns the data directory, the
// runtime the transport serves, and the supervised drain.
type HostProcess struct {
	deps        *HostDeps
	store       *storage.Store
	rt          *HostRuntime
	cancel      context.CancelFunc
	tasksMu     sync.Mutex
	tasks       []*supervise.Task
	storeClosed atomic.Bool
	// processProbe is shared by every spawn of this host, so they share the
	// containment probe and one descendant sweep.
	processProbe *process.SystemdProbe
	closeOnce    sync.Once
	closeErr     error
	vault        *vault.Service
	vendorStore  *vendorstore.Store
	vaultRef     atomic.Pointer[vault.Service]
	// vendorAdapter is the composed vendor adapter; composition-root state the
	// lifecycle tests inspect. nil for hosts without a vendor runtime.
	vendorAdapter *claude.Adapter
	// stopVendor stops every vendor session, the budget loop and the work-item
	// loops; it runs while the host's lifetime context is still live and is
	// idempotent.
	stopVendor func() error
	// waitVendorTasks waits for the tasks the vendor sessions started that no
	// actor owns; it runs after the lifetime context is cancelled.
	waitVendorTasks func() error
	// closeVendorStores closes the transcript read model and the vendor store.
	// It runs only once every writer has stopped, and is idempotent.
	closeVendorStores func() error
}

// StartHost opens the store — the data-directory lock is the liveness
// authority — builds the runtime from the incarnation value and wires the
// drain: transport first, store and lock last. The deps are a pointer because
// the struct is large and shared by the caller's wiring.
func StartHost(ctx context.Context, deps *HostDeps) (*HostProcess, error) {
	if err := validateHostDeps(deps); err != nil {
		return nil, err
	}
	cfg := deps.Config
	cfg.APIVersions = slices.Clone(cfg.APIVersions)
	store, err := openHostStore(ctx, deps)
	if err != nil {
		return nil, err
	}
	// The base context outlives StartHost; it is captured in the closures
	// below, never stored as a context field.
	base, cancel := context.WithCancel(ctx)
	hp := &HostProcess{deps: deps, store: store, cancel: cancel}
	hp.rt = newHostRuntime(cfg, store.Incarnation(), deps.Clock)
	if err := initHostTopics(hp, store, deps); err != nil {
		cancel()
		return nil, err
	}
	hp.rt.goTask = func(name string, fn func(context.Context) error) *supervise.Task {
		task := supervise.Go(base, name, fn)
		hp.tasksMu.Lock()
		hp.tasks = append(slices.DeleteFunc(hp.tasks, finishedWithoutError), task)
		hp.tasksMu.Unlock()
		return task
	}
	hp.rt.workspaces.StartFileWatch(hp.rt.goTask)
	hp.processProbe = process.NewSystemdProbe()
	langs, langErr := newLangService(deps, hp.rt.workspaces.domain, hp.rt.goTask, hp.processProbe)
	if langErr != nil {
		cancel()
		return nil, errors.Join(langErr, store.Close())
	}
	hp.rt.langs = langs
	hp.rt.drain = hp.runDrain
	if err := initVendor(ctx, base, hp, store, deps); err != nil {
		cancel()
		return nil, errors.Join(err, store.Close())
	}
	hp.rt.startGraceLoop()
	if hp.rt.interactions != nil {
		hp.rt.interactions.Start(base)
	}
	return hp, nil
}

func validateHostDeps(deps *HostDeps) error {
	if deps.Clock == nil {
		return errcode.New(errcode.InvalidArgument, "clock is nil")
	}
	if deps.IDs == nil {
		return errcode.New(errcode.InvalidArgument, "id generator is nil")
	}
	if deps.Transport == nil {
		return errcode.New(errcode.InvalidArgument, "transport is nil")
	}
	if len(deps.Config.APIVersions) == 0 {
		return errcode.New(errcode.InvalidArgument, "the host serves no api versions")
	}
	for _, v := range deps.Config.APIVersions {
		if _, err := parseAPIVersion(v); err != nil {
			return err
		}
	}
	return nil
}

// parseAPIVersion parses "v<N>" numerically; anything else is invalid.
func parseAPIVersion(v string) (int, error) {
	const invalid = "an api version must be \"v\" followed by digits"
	if len(v) < 2 || v[0] != 'v' {
		return 0, errcode.New(errcode.InvalidArgument, invalid)
	}
	for _, r := range v[1:] {
		if r < '0' || r > '9' {
			return 0, errcode.New(errcode.InvalidArgument, invalid)
		}
	}
	n, err := strconv.Atoi(v[1:])
	if err != nil || n <= 0 {
		return 0, errcode.New(errcode.InvalidArgument, invalid)
	}
	return n, nil
}

func openHostStore(ctx context.Context, deps *HostDeps) (*storage.Store, error) {
	store, err := storage.OpenStore(ctx, config.Config{DataDir: deps.DataDir}, deps.Clock, deps.IDs)
	if err != nil {
		var coded *errcode.Error
		if errors.As(err, &coded) {
			return nil, errcode.Wrap(coded.Code(), coded.Message(), err)
		}
		return nil, errcode.Wrap(errcode.Internal, "open the host store", err)
	}
	return store, nil
}

func initHostTopics(hp *HostProcess, store *storage.Store, deps *HostDeps) error {
	if terr := hp.rt.hub.RegisterEphemeral(TopicHost, hp.rt.hostTopicSnapshot, defaultEphemeralBufferCap); terr != nil {
		if serr := store.Close(); serr != nil {
			return errcode.Wrap(errcode.Internal, "register the host topic", errors.Join(terr, serr))
		}
		return terr
	}
	hp.rt.tags = environments.New()
	interactions, ierr := initInteractions(hp, deps, hp.rt.hub, hp.rt.tags)
	if ierr != nil {
		if serr := store.Close(); serr != nil {
			return errcode.Wrap(errcode.Internal, "create interaction service", errors.Join(ierr, serr))
		}
		return ierr
	}
	hp.rt.interactions = interactions
	env := deps.WorkspaceEnv
	if env == nil {
		env = config.ProcessEnv{}
	}
	paths, pathErr := workspace.ResolvePaths(env, os.UserHomeDir, store.DataDir())
	if pathErr != nil {
		if serr := store.Close(); serr != nil {
			return errcode.Wrap(errcode.Internal, "resolve workspace paths", errors.Join(pathErr, serr))
		}
		return publicWorkspaceError(pathErr)
	}
	domain := workspace.NewService(paths, store.DB(), deps.Clock, deps.IDs, workspace.WithGrantInvalidator(interactions.owner))
	workspaces, werr := NewWorkspaceService(domain, hp.rt.hub)
	if werr != nil {
		if serr := store.Close(); serr != nil {
			return errcode.Wrap(errcode.Internal, "create workspace service", errors.Join(werr, serr))
		}
		return werr
	}
	hp.rt.workspaces = workspaces
	// The app state works while the vault is locked, so it wires with the
	// rest of the topics, before any vendor or vault service starts.
	if aerr := initAppState(hp, store, deps); aerr != nil {
		return aerr
	}
	if merr := initWorkspaceMemory(hp, store, deps, domain); merr != nil {
		return merr
	}
	hp.rt.hostResources = resolveHostResources(deps.HostResources)
	hp.rt.heavy = newHeavySemaphore(hp.rt.hostResources, globalHostConfigReader(workspaces), deps.Clock, nil, hp.rt.goTask)
	return nil
}

// initAppState wires the app-state service, whose documents must work while
// the vault is locked, so it joins the topics before any vault-dependent
// service starts (host-api §5.2).
func initAppState(hp *HostProcess, store *storage.Store, deps *HostDeps) error {
	appStates, err := NewStateService(appstate.NewStore(store.DB()), hp.rt.hub, deps.Clock)
	if err != nil {
		if serr := store.Close(); serr != nil {
			return errcode.Wrap(errcode.Internal, "create app state service", errors.Join(err, serr))
		}
		return err
	}
	hp.rt.appStates = appStates
	return nil
}

// finishedWithoutError reports a task that has returned cleanly; the host drops
// it from its list so a long-lived host does not keep every task it ever
// started. A task that failed stays, so Close still reports its error.
func finishedWithoutError(task *supervise.Task) bool {
	select {
	case <-task.Done():
		return task.Wait() == nil
	default:
		return false
	}
}

// runDrain is the injected drain: the transport step, then the writers, then
// the store and lock last, bounded by the configured deadline through the
// injected clock.
func (hp *HostProcess) runDrain(ctx context.Context, force bool, reason string) error {
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	if !force && hp.rt.cfg.DrainTimeout > 0 {
		timer := hp.rt.clk.NewTimer(hp.rt.cfg.DrainTimeout)
		defer timer.Stop()
		hp.rt.goTask("app.host-drain-deadline", func(context.Context) error {
			select {
			case <-timer.C():
				cancel()
			case <-ctx.Done():
			}
			return nil
		})
	}
	if hp.rt.interactions != nil {
		hp.rt.interactions.CancelPending()
	}
	derr := hp.deps.Transport.Drain(ctx, force)
	hp.rt.langs.Close()
	// The drain runs inside a supervised task, so it cannot wait for itself;
	// Close waits for it later.
	verr := errors.Join(hp.stopWriters(true), hp.closeVendorStores())
	serr := hp.store.Close()
	hp.storeClosed.Store(true)
	if derr == nil && verr == nil && serr == nil {
		return nil
	}
	return errcode.Wrap(errcode.Internal, "the host drain did not finish cleanly", errors.Join(derr, verr, serr))
}

// Stop begins the drain; the reason names the trigger in the log.
func (hp *HostProcess) Stop(reason string) { hp.rt.Stop(reason) }

// Close tears the host down: it cancels the base context, waits for every
// supervised task, closes the store if the drain has not already, and is
// idempotent. A drain still in progress is waited for.
func (hp *HostProcess) Close() error {
	hp.closeOnce.Do(func() {
		hp.rt.langs.Close()
		hp.closeErr = hp.stopWriters(false)
		if hp.rt.interactions != nil {
			hp.closeErr = errors.Join(hp.closeErr, hp.rt.interactions.Close())
		}
		hp.closeErr = errors.Join(hp.closeErr, hp.closeVendorStores())
		if !hp.storeClosed.Load() {
			if err := hp.store.Close(); err != nil {
				hp.closeErr = errors.Join(hp.closeErr, err)
			}
		}
		hp.rt.closeDrained()
	})
	return hp.closeErr
}

// stopWriters stops everything that writes under the data directory, in the
// order that keeps each writer's dependencies open until it has finished:
//
//  1. the vendor sessions stop and leave their stop proofs, with the lifetime
//     context still live (F9.2), and nothing new starts once they are closed;
//  2. the lifetime context is cancelled and every supervised task is joined,
//     including the team loops and the tasks the vendor sessions started;
//  3. only then may the caller close the vendor stores and the host store.
//
// A writer that outlives the store close touches fugue.db (and its journal)
// after the data-directory lock is released, which a host started on the same
// directory, or a test cleanup, observes as a directory that is still being
// written. fromDrain is true inside the drain task, which must not wait for
// itself.
func (hp *HostProcess) stopWriters(fromDrain bool) error {
	err := hp.stopVendor()
	hp.cancel()
	waitErr := hp.waitTasks(fromDrain)
	if fromDrain {
		// A failed task stays listed, so Close reports it; the drain's own
		// result keeps to the transport and the stores.
		waitErr = nil
	}
	err = errors.Join(err, waitErr, hp.waitVendorTasks())
	hp.processProbe.Close()
	return err
}

// waitTasks waits for every supervised task, re-checking for tasks spawned
// while waiting (a grace goroutine may start the drain as Close cancels). It
// leaves the list intact, so a Close that runs beside a drain still joins what
// the drain joined. The drain task is skipped when the caller is that task.
func (hp *HostProcess) waitTasks(skipDrain bool) error {
	var waitErr error
	seen := make(map[*supervise.Task]bool)
	for {
		hp.tasksMu.Lock()
		tasks := slices.Clone(hp.tasks)
		hp.tasksMu.Unlock()
		progressed := false
		for _, task := range tasks {
			if seen[task] || (skipDrain && task.Name() == drainTaskName) {
				continue
			}
			seen[task] = true
			progressed = true
			if err := task.Wait(); err != nil {
				waitErr = errors.Join(waitErr, err)
			}
		}
		if !progressed {
			return waitErr
		}
	}
}

func initInteractions(hp *HostProcess, deps *HostDeps, hub *EventHub, tags interaction.TagPolicy) (*InteractionService, error) {
	owner, err := interaction.NewOwner(&interaction.Config{
		Clock:     deps.Clock,
		IDs:       deps.IDs,
		Responder: nil,
		// The topic and every ticket share the host incarnation (FUG-178).
		Incarnation: hp.rt.incarnation.IncarnationID,
		Headless:    false,
		TagPolicy:   tags,
		VaultLocked: func() bool {
			v := hp.vaultRef.Load()
			return v == nil || v.Snapshot().State != vault.StateUnlocked
		},
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "create interaction owner", err)
	}
	owner.SetVaultLocked(true)
	return NewInteractionService(owner, hub, deps.Clock)
}
