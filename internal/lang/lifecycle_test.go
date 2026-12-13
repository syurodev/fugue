package lang

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/fakelsp"
)

// TestNoServerRunsWithoutConsent is FE-E06: with no consent, or a refusal,
// nothing is spawned and the error says why; allowing starts it; refusing
// again stops it.
func TestNoServerRunsWithoutConsent(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	for _, consent := range []string{ConsentAsk, ConsentDeny} {
		e.ws.consent = consent
		_, err := e.definition(testWorkspace)
		wantCode(t, err, errcode.LangConsentRequired)
		wantCode(t, e.m.Sync(t.Context(), e.ref(testWorkspace), 1, "x", false), errcode.LangConsentRequired)
		if n := e.tableSize(); n != 0 {
			t.Fatalf("consent %s: %d servers exist, want none", consent, n)
		}
		if e.clk.Pending() != 0 {
			t.Fatalf("consent %s: %d timers armed, want none", consent, e.clk.Pending())
		}
	}
	if err := e.m.SetConsent(t.Context(), testWorkspace, true); err != nil {
		t.Fatal(err)
	}
	if _, err := e.definition(testWorkspace); err != nil {
		t.Fatal(err)
	}
	if got := e.running(); len(got) != 1 {
		t.Fatalf("running = %v, want one server", got)
	}
	if err := e.m.SetConsent(t.Context(), testWorkspace, false); err != nil {
		t.Fatal(err)
	}
	if n := e.tableSize(); n != 0 || !e.exited() {
		t.Fatalf("after a refusal: %d servers, exited=%v; want none and a clean exit", n, e.exited())
	}
}

func TestAnIdleManagerHoldsNothing(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	infos, err := e.m.List(t.Context(), testWorkspace)
	if err != nil || len(infos) != 1 || infos[0].State != StateStopped || !infos[0].Installed || infos[0].Consent != ConsentAllow {
		t.Fatalf("list = (%+v, %v)", infos, err)
	}
	if e.tableSize() != 0 || e.clk.Pending() != 0 {
		t.Fatalf("an idle manager holds %d servers and %d timers", e.tableSize(), e.clk.Pending())
	}
}

// TestAServerStopsAfterTenIdleMinutes is FE-E06 on the fake clock; a request in
// between restarts the count.
func TestAServerStopsAfterTenIdleMinutes(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	if _, err := e.definition(testWorkspace); err != nil {
		t.Fatal(err)
	}
	e.waitTimers(1)
	e.clk.Advance(9 * time.Minute)
	if _, err := e.definition(testWorkspace); err != nil {
		t.Fatal(err)
	}
	e.clk.Advance(2 * time.Minute) // the first idle timer fires; the server was used 2 minutes ago
	e.waitTimers(1)
	if got := e.running(); len(got) != 1 {
		t.Fatalf("running = %v, want the server to live on", got)
	}
	e.clk.Advance(8 * time.Minute)
	testutil.Poll(t, "the idle stop", func() bool { return e.tableSize() == 0 })
	if !e.exited() {
		t.Fatal("the server did not get the exit notification")
	}
	if !strings.Contains(e.logText(), "idle, stopping") {
		t.Fatalf("the log does not say why the server stopped:\n%s", e.logText())
	}
	// The next request starts it again.
	if _, err := e.definition(testWorkspace); err != nil {
		t.Fatal(err)
	}
	if got := e.running(); len(got) != 1 {
		t.Fatalf("running = %v, want a fresh server", got)
	}
}

// TestAtMostFourServersRun is FE-E06: the fifth request stops the least
// recently used server.
func TestAtMostFourServersRun(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	for i := 1; i <= MaxServers; i++ {
		if _, err := e.definition(fmt.Sprintf("ws%d", i)); err != nil {
			t.Fatal(err)
		}
		e.clk.Advance(time.Second)
	}
	if _, err := e.definition("ws1"); err != nil { // ws2 is now the least recently used
		t.Fatal(err)
	}
	e.clk.Advance(time.Second)
	if _, err := e.definition("ws5"); err != nil {
		t.Fatal(err)
	}
	got := e.running()
	want := []string{"ws1", "ws3", "ws4", "ws5"}
	if strings.Join(got, ",") != strings.Join(want, ",") || e.tableSize() != MaxServers {
		t.Fatalf("running = %v (table %d), want %v", got, e.tableSize(), want)
	}
}

func TestParallelRequestsShareOneServer(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	tasks := make([]*supervise.Task, 0, 8)
	for range 8 {
		tasks = append(tasks, supervise.Go(t.Context(), "test.definition", func(ctx context.Context) error {
			_, err := e.definitionCtx(ctx, testWorkspace)
			return err
		}))
	}
	for _, task := range tasks {
		if err := task.Wait(); err != nil {
			t.Error(err)
		}
	}
	if got := e.running(); len(got) != 1 {
		t.Fatalf("running = %v, want one server", got)
	}
}

// TestARestartBudgetThenFailed is FE-E06: a server that dies is restarted after
// a backoff that doubles, at most three times in five minutes, then it stays
// failed until the window has passed.
func TestARestartBudgetThenFailed(t *testing.T) {
	t.Parallel()
	e := newEnv(t, withMode(fakelsp.CrashOnStart))
	_, err := e.definition(testWorkspace)
	wantCode(t, err, errcode.LangServerFailed)
	for i, backoff := range []time.Duration{RestartBackoff, 2 * RestartBackoff, 4 * RestartBackoff} {
		// The previous attempt's dead server must be out of the table, or the
		// request below is answered from it and arms no backoff timer.
		e.waitServersGone()
		done := make(chan error, 1)
		supervise.Go(t.Context(), "test.definition", func(ctx context.Context) error {
			_, derr := e.definitionCtx(ctx, testWorkspace)
			done <- derr
			return nil
		})
		e.waitTimers(2) // the request deadline and the backoff
		e.clk.Advance(backoff)
		wantCode(t, testutil.Await(t, done), errcode.LangServerFailed)
		if got := e.deathCount(); got != i+2 {
			t.Fatalf("after restart %d: %d deaths, want %d", i+1, got, i+2)
		}
	}
	// Four deaths: one start and three restarts. The fifth request is refused
	// at once, with no process and no timer.
	_, err = e.definition(testWorkspace)
	wantCode(t, err, errcode.LangServerFailed)
	if infos := e.list(); infos[0].State != StateFailed {
		t.Fatalf("list = %+v, want state failed", infos)
	}
	// The failed server is gone from the table before the window is judged.
	testutil.Poll(t, "the failed server leaves the table", func() bool { return e.tableSize() == 0 })
	e.clk.Advance(RestartWindow)
	if infos := e.list(); infos[0].State != StateStopped {
		t.Fatalf("state after the window = %s, want stopped", infos[0].State)
	}
	_, err = e.definition(testWorkspace)
	wantCode(t, err, errcode.LangServerFailed) // allowed to start again (and dies again)
	if got := e.deathCount(); got != 1 {
		t.Fatalf("deaths after the window = %d, want 1", got)
	}
}

func TestAServerThatDiesAfterTheHandshakeIsRestartedOnTheNextRequest(t *testing.T) {
	t.Parallel()
	e := newEnv(t, withMode(fakelsp.DieAfterInit))
	_, err := e.definition(testWorkspace)
	wantCode(t, err, errcode.LangServerFailed)
	testutil.Poll(t, "the death is recorded", func() bool { return e.deathCount() == 1 && e.tableSize() == 0 })
}

func TestNoServerForTheLanguage(t *testing.T) {
	t.Parallel()
	e := newEnv(t, withCommand("fugue-no-such-language-server"))
	_, err := e.definition(testWorkspace)
	wantCode(t, err, errcode.LangNoServer)
	if !strings.Contains(err.Error(), "install fugue-no-such-language-server") {
		t.Fatalf("the error does not name the command to install: %v", err)
	}
	if infos := e.list(); infos[0].Installed {
		t.Fatalf("list reports a missing server as installed: %+v", infos[0])
	}
	e.writeFile("notes.txt", "x")
	_, err = e.m.Definition(t.Context(), DocRef{WorkspaceID: testWorkspace, RootName: testRoot, Path: "notes.txt"}, 0, 0)
	wantCode(t, err, errcode.LangNoServer)
	if e.tableSize() != 0 {
		t.Fatal("a server was started without an installed command")
	}
}

func TestSafeLookPathRefusesARelativeResult(t *testing.T) {
	t.Setenv("PATH", "relative-bin-dir")
	dir := t.TempDir()
	t.Chdir(dir)
	if err := os.MkdirAll(filepath.Join(dir, "relative-bin-dir"), 0o700); err != nil {
		t.Fatal(err)
	}
	testutil.WriteExecutable(t, filepath.Join(dir, "relative-bin-dir", "gopls"), []byte("#!/bin/sh\n"))
	if path, err := safeLookPath("gopls"); err == nil {
		t.Fatalf("a relative PATH entry resolved to %q", path)
	}
	if _, err := safeLookPath("fugue-no-such-language-server"); err == nil {
		t.Fatal("a missing command resolved")
	}
}

func TestSyncDocumentSendsOpenChangeAndClose(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	ref := e.ref(testWorkspace)
	ctx := t.Context()
	if err := e.m.Sync(ctx, ref, 1, "package main\n", true); err != nil {
		t.Fatal(err)
	}
	if e.tableSize() != 0 {
		t.Fatal("closing a document started a server")
	}
	for _, step := range []struct {
		version int64
		closed  bool
	}{{1, false}, {2, false}, {2, false}, {1, false}, {0, true}} {
		if err := e.m.Sync(ctx, ref, step.version, "package main\n", step.closed); err != nil {
			t.Fatal(err)
		}
	}
	// The repeated and the stale version are ignored.
	testutil.Poll(t, "three notifications", func() bool { return len(e.notifications()) >= 3 })
	want := []string{"textDocument/didOpen 1", "textDocument/didChange 2", "textDocument/didClose 0"}
	if got := e.notifications(); strings.Join(got, "|") != strings.Join(want, "|") {
		t.Fatalf("notifications = %q, want %q", got, want)
	}
}

func TestSyncDocumentBounds(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	ctx := t.Context()
	wantCode(t, e.m.Sync(ctx, e.ref(testWorkspace), 1, strings.Repeat("x", MaxDocBytes+1), false), errcode.InvalidArgument)
	for i := range MaxDocs {
		name := fmt.Sprintf("f%d.go", i)
		e.writeFile(name, "x")
		if syncErr := e.m.Sync(ctx, DocRef{WorkspaceID: testWorkspace, RootName: testRoot, Path: name}, 1, "x", false); syncErr != nil {
			t.Fatal(syncErr)
		}
	}
	wantCode(t, e.m.Sync(ctx, e.ref(testWorkspace), 1, "x", false), errcode.InvalidArgument)
}

// TestNoContentOrServerTextInLogs is FE-E08: document text, a server's error
// message, its log messages and its stderr never reach a log, at any level.
func TestNoContentOrServerTextInLogs(t *testing.T) {
	t.Parallel()
	e := newEnv(t, withMode(fakelsp.Chatty))
	const secret = "TOP-SECRET-BODY"
	if err := e.m.Sync(t.Context(), e.ref(testWorkspace), 1, "package main // "+secret, false); err != nil {
		t.Fatal(err)
	}
	if _, err := e.definition(testWorkspace); err != nil {
		t.Fatal(err)
	}
	testutil.Poll(t, "the sync is recorded", func() bool { return len(e.notifications()) >= 1 })
	e.m.Close()
	logs := e.logText()
	for _, leak := range []string{secret, "secret-source-text", "document text", "cannot define", e.root} {
		if strings.Contains(logs, leak) {
			t.Fatalf("the log holds %q:\n%s", leak, logs)
		}
	}
	if !strings.Contains(logs, "language server started") || !strings.Contains(logs, "language server stopped") {
		t.Fatalf("the lifecycle is not logged:\n%s", logs)
	}
}

func TestCloseStopsEveryServerAndRefusesNewOnes(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	for _, ws := range []string{"ws1", "ws2"} {
		if _, err := e.definition(ws); err != nil {
			t.Fatal(err)
		}
	}
	e.m.Close()
	if e.tableSize() != 0 || !e.exited() {
		t.Fatalf("after Close: %d servers, exited=%v", e.tableSize(), e.exited())
	}
	_, err := e.definition("ws1")
	wantCode(t, err, errcode.Unavailable)
}

func TestNewNeedsItsDependencies(t *testing.T) {
	t.Parallel()
	if _, err := New(&Config{}); err == nil {
		t.Fatal("a manager without dependencies was built")
	}
}
