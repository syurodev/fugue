package lang

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os/exec"
	"path/filepath"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/process"
)

// The limits of file editor §5.3.
const (
	// MaxServers is the most servers that run at once on the whole host; a
	// fifth request stops the least recently used one.
	MaxServers = 4
	// IdleTTL is how long a server may go without a request before it stops.
	IdleTTL = 10 * time.Minute
	// RequestTimeout bounds one GoToDefinition or SyncDocument, startup
	// included.
	RequestTimeout = 5 * time.Second
	// RestartWindow and MaxRestarts bound the restarts of a server that dies:
	// at most three in five minutes, then it is failed until the window passes.
	RestartWindow = 5 * time.Minute
	MaxRestarts   = 3
	// RestartBackoff is the wait before the first restart; it doubles for each
	// death in the window.
	RestartBackoff = time.Second
	// initTimeout bounds the LSP initialize handshake.
	initTimeout = 30 * time.Second
	// MaxDocBytes bounds the text of one synced document and MaxDocs the
	// documents a server holds open.
	MaxDocBytes = 1 << 20
	MaxDocs     = 64
	// MaxLocations bounds the locations taken from one definition answer.
	MaxLocations = 50
)

// GoFunc starts a supervised goroutine on the host's context.
type GoFunc func(name string, fn func(context.Context) error) *supervise.Task

// Config wires a Manager. Workspaces, Clock and Go are required.
type Config struct {
	Workspaces Workspaces
	Clock      clock.Clock
	// ProcessClock drives the process stop order, which polls the operating
	// system; nil means Clock. A test that drives Clock by hand gives it real
	// timers here.
	ProcessClock clock.Clock
	Go           GoFunc
	// Env is the host environment; only an allowlist of it reaches a server.
	Env []string
	// XDGRuntimeDir and Probe contain a server in a user systemd scope on Linux
	// as the vendor runtime does; both are optional.
	XDGRuntimeDir string
	Probe         *process.SystemdProbe
	// Servers is the table of known servers; nil means DefaultServers.
	Servers []Spec
	// LookPath finds a server's executable; nil means exec.LookPath restricted
	// to absolute results.
	LookPath func(string) (string, error)
	Logger   *slog.Logger
}

// Manager runs the language servers of the host. Its zero state holds no
// process, timer or goroutine: the first request for a language starts them.
type Manager struct {
	ws       Workspaces
	clk      clock.Clock
	procClk  clock.Clock
	goTask   GoFunc
	env      []string
	xdgDir   string
	probe    *process.SystemdProbe
	table    []Spec
	lookPath func(string) (string, error)
	log      *slog.Logger

	mu      sync.Mutex
	servers map[serverKey]*instance
	deaths  map[serverKey][]time.Time
	seq     int64
	closed  bool
}

// serverKey is one process: a server for a language in one root.
type serverKey struct {
	workspaceID string
	rootName    string
	language    string
}

// serverEnvAllowlist is the host environment a server may inherit: enough to
// find its toolchain and caches, never a secret of the vault or a Fugue
// variable (tool system §7.3).
func serverEnvAllowlist() []string {
	return append(process.DefaultAllowlist(), "TMPDIR", "GOPATH", "GOROOT", "GOMODCACHE", "GOCACHE", "CARGO_HOME", "RUSTUP_HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME")
}

// New builds a Manager from cfg.
func New(cfg *Config) (*Manager, error) {
	if cfg.Workspaces == nil || cfg.Clock == nil || cfg.Go == nil {
		return nil, errcode.New(errcode.InvalidArgument, "the language server manager needs workspaces, a clock and a supervisor")
	}
	m := &Manager{
		ws: cfg.Workspaces, clk: cfg.Clock, goTask: cfg.Go, xdgDir: cfg.XDGRuntimeDir, probe: cfg.Probe,
		table: cfg.Servers, lookPath: cfg.LookPath, log: cfg.Logger,
		env:     process.FilterEnv(cfg.Env, serverEnvAllowlist(), nil, nil),
		servers: map[serverKey]*instance{}, deaths: map[serverKey][]time.Time{},
	}
	m.procClk = cfg.ProcessClock
	if m.procClk == nil {
		m.procClk = cfg.Clock
	}
	if m.table == nil {
		m.table = DefaultServers()
	}
	if m.lookPath == nil {
		m.lookPath = safeLookPath
	}
	if m.log == nil {
		m.log = slog.Default()
	}
	if m.probe == nil {
		m.probe = process.NewSystemdProbe()
	}
	return m, nil
}

// safeLookPath finds an executable in PATH and refuses a relative result, so a
// workspace directory on PATH cannot plant a server.
func safeLookPath(name string) (string, error) {
	path, err := exec.LookPath(name)
	if err != nil {
		return "", errcode.Wrap(errcode.NotFound, "the language server is not installed", err)
	}
	if !filepath.IsAbs(path) {
		return "", errcode.New(errcode.NotFound, "the language server resolves to a relative path")
	}
	return path, nil
}

// List reports, for every known language, its server command, whether it is
// installed, its state in the workspace and the workspace's consent.
func (m *Manager) List(ctx context.Context, workspaceID string) ([]ServerInfo, error) {
	consent, err := m.ws.LanguageConsent(ctx, workspaceID)
	if err != nil {
		return nil, fmt.Errorf("lang: consent: %w", err)
	}
	out := make([]ServerInfo, 0, len(m.table))
	for i := range m.table {
		spec := &m.table[i]
		_, lookErr := m.lookPath(spec.Command)
		out = append(out, ServerInfo{
			Language: spec.Language, Command: spec.Command, Installed: lookErr == nil,
			State: m.stateOf(workspaceID, spec.Language), Consent: consent,
		})
	}
	return out, nil
}

// stateOf is the most advanced state among the workspace's servers of a
// language: ready, then starting, then failed.
func (m *Manager) stateOf(workspaceID, language string) State {
	m.mu.Lock()
	defer m.mu.Unlock()
	state := StateStopped
	now := m.clk.Now()
	for key, inst := range m.servers {
		// A server on its way out is not running any more, whatever it was.
		if key.workspaceID == workspaceID && key.language == language && !inst.stopping {
			state = better(state, inst.state)
		}
	}
	for key, ds := range m.deaths {
		if key.workspaceID == workspaceID && key.language == language && len(recent(ds, now)) > MaxRestarts {
			state = better(state, StateFailed)
		}
	}
	return state
}

func better(a, b State) State {
	rank := map[State]int{StateStopped: 0, StateFailed: 1, StateStarting: 2, StateReady: 3}
	if rank[b] > rank[a] {
		return b
	}
	return a
}

// recent keeps the deaths still inside the restart window.
func recent(deaths []time.Time, now time.Time) []time.Time {
	var out []time.Time
	for _, d := range deaths {
		if now.Sub(d) < RestartWindow {
			out = append(out, d)
		}
	}
	return out
}

// SetConsent records the user's choice for the workspace. Refusing it stops
// the workspace's servers at once.
func (m *Manager) SetConsent(ctx context.Context, workspaceID string, allowed bool) error {
	if err := m.ws.SetLanguageConsent(ctx, workspaceID, allowed); err != nil {
		return fmt.Errorf("lang: set consent: %w", err)
	}
	if !allowed {
		m.stopWorkspace(workspaceID)
	}
	return nil
}

// prepared is a request that passed every check short of starting a server.
type prepared struct {
	doc  Document
	spec *Spec
	exe  string
	id   string
	key  serverKey
}

// prepare resolves the document with the workspace's rules, finds the table
// row and the installed executable, and checks the consent. Nothing is spawned
// before all four pass.
func (m *Manager) prepare(ctx context.Context, ref DocRef) (*prepared, error) {
	doc, err := m.ws.ResolveDocument(ctx, ref.WorkspaceID, ref.RootName, ref.Path)
	if err != nil {
		return nil, fmt.Errorf("lang: resolve document: %w", err)
	}
	spec, langID := find(m.table, doc.Abs)
	if spec == nil {
		return nil, errcode.New(errcode.LangNoServer, "no language server is known for this file type")
	}
	exe, err := m.lookPath(spec.Command)
	if err != nil {
		return nil, errcode.New(errcode.LangNoServer, "no language server for "+spec.Language+"; install "+spec.Command)
	}
	consent, err := m.ws.LanguageConsent(ctx, ref.WorkspaceID)
	if err != nil {
		return nil, fmt.Errorf("lang: consent: %w", err)
	}
	if consent != ConsentAllow {
		return nil, errcode.New(errcode.LangConsentRequired, "the workspace has not allowed language servers to run")
	}
	return &prepared{doc: doc, spec: spec, exe: exe, id: langID, key: serverKey{ref.WorkspaceID, doc.RootName, spec.Language}}, nil
}

// publicErr maps what the client layer returns to a typed public error.
func publicErr(err error) error {
	var coded *errcode.Error
	switch {
	case err == nil:
		return nil
	case errors.Is(err, errTimeout):
		return errcode.New(errcode.LangTimeout, "the language server did not answer in time")
	case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
		return errcode.Wrap(errcode.Canceled, "the request was canceled", err)
	case errors.Is(err, errServerGone), !errors.As(err, &coded):
		return errcode.Wrap(errcode.LangServerFailed, "the language server failed", err)
	default:
		return err
	}
}
