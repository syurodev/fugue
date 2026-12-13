package lang

import (
	"context"
	"encoding/json"
	"log/slog"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/fakelsp"
)

const (
	testRoot      = "main"
	testMainGo    = "main.go"
	testWorkspace = "ws1"
)

// fakeWorkspaces is the workspace port with in-memory consent and a simple
// version of the path rules: the real rules are tested in internal/workspace
// and, with a real host, in internal/app.
type fakeWorkspaces struct {
	mu      sync.Mutex
	consent string
	rootDir string
	refused []string
}

func (f *fakeWorkspaces) LanguageConsent(context.Context, string) (string, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.consent, nil
}

func (f *fakeWorkspaces) SetLanguageConsent(_ context.Context, _ string, allowed bool) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.consent = ConsentDeny
	if allowed {
		f.consent = ConsentAllow
	}
	return nil
}

func (f *fakeWorkspaces) ResolveDocument(_ context.Context, _, _, path string) (Document, error) {
	return Document{RootName: testRoot, RootDir: f.rootDir, Abs: filepath.Join(f.rootDir, path)}, nil
}

func (f *fakeWorkspaces) ClassifyLocation(_ context.Context, _, abs string) (Place, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	switch {
	case !filepath.IsAbs(abs) || slices.Contains(strings.Split(abs, "/"), ".git"):
		f.refused = append(f.refused, abs)
		return Place{}, errcode.New(errcode.WorkspacePathDenied, "refused")
	case strings.HasPrefix(abs, f.rootDir+"/"):
		return Place{Inside: true, RootName: testRoot, Path: strings.TrimPrefix(abs, f.rootDir+"/"), Abs: abs}, nil
	default:
		return Place{Abs: abs}, nil
	}
}

// env is one Manager over a fake language server on a fake clock.
type env struct {
	t      *testing.T
	m      *Manager
	clk    *clock.Fake
	ws     *fakeWorkspaces
	logs   *testutil.SyncBuffer
	root   string
	result string
}

type envOption func(*envConfig)

type envConfig struct {
	mode    string
	command string
}

func withMode(mode string) envOption { return func(c *envConfig) { c.mode = mode } }

func withCommand(command string) envOption { return func(c *envConfig) { c.command = command } }

func newEnv(t *testing.T, opts ...envOption) *env {
	t.Helper()
	cfg := envConfig{mode: fakelsp.Normal}
	for _, o := range opts {
		o(&cfg)
	}
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	if cfg.command == "" {
		cfg.command = exe
	}
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	e := &env{t: t, clk: clock.NewFake(time.Date(2026, 12, 12, 9, 0, 0, 0, time.UTC)), logs: &testutil.SyncBuffer{}, root: root}
	e.ws = &fakeWorkspaces{consent: ConsentAllow, rootDir: root}
	e.result = filepath.Join(t.TempDir(), "result.json")
	e.writeFile(testMainGo, "package main\n")
	table := []Spec{{Language: "go", Command: cfg.command, Args: fakelsp.Args(cfg.mode, e.result), Files: map[string]string{".go": "go"}}}
	m, err := New(&Config{
		Workspaces: e.ws, Clock: e.clk, ProcessClock: testutil.OSClock(), Servers: table,
		Go: func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		},
		Env:    os.Environ(),
		Logger: slog.New(slog.NewTextHandler(e.logs, &slog.HandlerOptions{Level: slog.LevelDebug})),
	})
	if err != nil {
		t.Fatal(err)
	}
	e.m = m
	t.Cleanup(m.Close)
	return e
}

func (e *env) writeFile(name, content string) {
	e.t.Helper()
	if err := os.WriteFile(filepath.Join(e.root, name), []byte(content), 0o600); err != nil {
		e.t.Fatal(err)
	}
}

// setResult sets the JSON the fake server answers a definition request with.
func (e *env) setResult(result string) {
	e.t.Helper()
	if err := os.WriteFile(e.result, []byte(result), 0o600); err != nil {
		e.t.Fatal(err)
	}
}

func (e *env) ref(workspaceID string) DocRef {
	return DocRef{WorkspaceID: workspaceID, RootName: testRoot, Path: testMainGo}
}

func (e *env) definition(workspaceID string) ([]Location, error) {
	return e.definitionCtx(e.t.Context(), workspaceID)
}

func (e *env) definitionCtx(ctx context.Context, workspaceID string) ([]Location, error) {
	return e.m.Definition(ctx, e.ref(workspaceID), 0, 0)
}

// running lists the workspaces that have a server in the table.
func (e *env) running() []string {
	e.m.mu.Lock()
	defer e.m.mu.Unlock()
	var out []string
	for k, inst := range e.m.servers {
		if !inst.stopping {
			out = append(out, k.workspaceID)
		}
	}
	slices.Sort(out)
	return out
}

func (e *env) tableSize() int {
	e.m.mu.Lock()
	defer e.m.mu.Unlock()
	return len(e.m.servers)
}

// waitServersGone returns once every server in the table has run to its end,
// which includes leaving the table. A start that failed unblocks its request
// when ready closes, before the instance is stopped and removed; a request
// sent in that window is answered from the dead instance and never reaches
// the restart gate.
func (e *env) waitServersGone() {
	e.t.Helper()
	e.m.mu.Lock()
	tasks := make([]*supervise.Task, 0, len(e.m.servers))
	for _, inst := range e.m.servers {
		tasks = append(tasks, inst.task)
	}
	e.m.mu.Unlock()
	for _, task := range tasks {
		testutil.Await(e.t, task.Done())
	}
}

func (e *env) deathCount() int {
	e.m.mu.Lock()
	defer e.m.mu.Unlock()
	return len(e.m.deaths[serverKey{testWorkspace, testRoot, "go"}])
}

// list reports the language table of the test workspace.
func (e *env) list() []ServerInfo {
	e.t.Helper()
	infos, err := e.m.List(e.t.Context(), testWorkspace)
	if err != nil {
		e.t.Fatal(err)
	}
	return infos
}

// notifications reads what the fake server recorded.
func (e *env) notifications() []string {
	raw, err := os.ReadFile(fakelsp.LogPath(e.result))
	if err != nil {
		return nil
	}
	return strings.Split(strings.TrimSpace(string(raw)), "\n")
}

func (e *env) exited() bool {
	_, err := os.Stat(fakelsp.ExitedPath(e.result))
	return err == nil
}

// advanceUntilIdle runs the clock until the manager holds the given number of
// timers: the goroutine under test arms its timer on its own schedule.
func (e *env) waitTimers(n int) {
	e.t.Helper()
	testutil.Spin(e.t, "timers armed", func() bool { return e.clk.Pending() >= n })
}

func jsonLocation(path string, line, char int) string {
	b, err := json.Marshal(map[string]any{
		"uri":   "file://" + path,
		"range": map[string]any{"start": map[string]int{"line": line, "character": char}, "end": map[string]int{"line": line, "character": char + 1}},
	})
	if err != nil {
		panic(err)
	}
	return string(b)
}

func (e *env) logText() string { return e.logs.String() }
