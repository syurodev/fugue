package database

import (
	"context"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

// sessionFixture is a fixture with one saved connection of the fake driver.
func (f *fixture) sessionConn(name string) Connection {
	f.t.Helper()
	c := pgConn(name)
	return f.saveWithPassword(&c)
}

func (f *fixture) openSession(connID string) SessionInfo {
	f.t.Helper()
	info, err := f.svc.OpenSession(f.t.Context(), connID, testWS)
	if err != nil {
		f.t.Fatalf("OpenSession: %v", err)
	}
	return info
}

func (f *fixture) run(sessionID, sql string) RunOutput {
	f.t.Helper()
	out, err := f.svc.RunQuery(f.t.Context(), &RunInput{SessionID: sessionID, WorkspaceID: testWS, SQL: sql})
	if err != nil {
		f.t.Fatalf("RunQuery(%q): %v", sql, err)
	}
	return out
}

// DB-11: a session is at most 16 per connection, and closing one frees a place.
func TestDBE06SessionLimitPerConnection(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	other := f.sessionConn("b")
	var first SessionInfo
	for i := range MaxSessionsPerConnection {
		info := f.openSession(c.ID)
		if i == 0 {
			first = info
		}
	}
	_, err := f.svc.OpenSession(t.Context(), c.ID, testWS)
	wantCode(t, err, errcode.DatabaseSessionLimit)
	f.openSession(other.ID) // the limit is per connection
	if err := f.svc.CloseSession(t.Context(), first.ID, testWS); err != nil {
		t.Fatal(err)
	}
	f.openSession(c.ID)
}

// Every session has a connection of its own (DB-11).
func TestDBE06EachSessionHasItsOwnConnection(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	s1, s2 := f.openSession(c.ID), f.openSession(c.ID)
	f.run(s1.ID, "SET x = 1")
	f.run(s2.ID, sqlSelect1)
	if got := f.driver.conn(0).executed(); len(got) != 1 || got[0] != "SET x = 1" {
		t.Fatalf("first session ran %v", got)
	}
	if got := f.driver.conn(1).executed(); len(got) != 1 || got[0] != sqlSelect1 {
		t.Fatalf("second session ran %v", got)
	}
}

// Workspace visibility on every RPC: a workspace connection's session is its
// workspace's, and a global connection's session still belongs to whoever opened
// it.
func TestSessionsAreIsolatedByWorkspace(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	ws := wsConn("ws-conn", testWS)
	wsSaved := f.saveWithPassword(&ws)
	global := f.sessionConn("global")
	_, err := f.svc.OpenSession(t.Context(), wsSaved.ID, "ws-2")
	wantCode(t, err, errcode.DatabaseNotFound)
	sess := f.openSession(global.ID)
	in := &RunInput{SessionID: sess.ID, WorkspaceID: "ws-2", SQL: sqlSelect1}
	_, err = f.svc.RunQuery(t.Context(), in)
	wantCode(t, err, errcode.DatabaseSessionNotFound)
	_, err = f.svc.FetchPage(t.Context(), sess.ID, "ws-2", "q", 10)
	wantCode(t, err, errcode.DatabaseSessionNotFound)
	_, err = f.svc.CancelQuery(t.Context(), sess.ID, "ws-2")
	wantCode(t, err, errcode.DatabaseSessionNotFound)
	_, err = f.svc.TransactionState(t.Context(), sess.ID, "ws-2")
	wantCode(t, err, errcode.DatabaseSessionNotFound)
	_, err = f.svc.Commit(t.Context(), sess.ID, "ws-2")
	wantCode(t, err, errcode.DatabaseSessionNotFound)
	_, err = f.svc.FetchCell(t.Context(), sess.ID, "ws-2", "q", 0, 0, 0)
	wantCode(t, err, errcode.DatabaseSessionNotFound)
	if err := f.svc.CloseSession(t.Context(), sess.ID, "ws-2"); err != nil {
		t.Fatalf("a foreign close = %v, want a silent no-op", err)
	}
	f.run(sess.ID, sqlSelect1) // still open and the owner's
}

// A connection that is deleted or edited closes its sessions.
func TestDeleteAndSaveCloseTheSessions(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	f.openSession(c.ID)
	if err := f.svc.Delete(t.Context(), c.ID, testWS); err != nil {
		t.Fatal(err)
	}
	testutil.Await(t, f.driver.conn(0).discarded)
	d := f.sessionConn("d")
	f.openSession(d.ID)
	d.Comment = "edited"
	f.save(&d)
	testutil.Await(t, f.driver.conn(1).discarded)
}

// DB-11, DB-E28: a session closes after 30 minutes idle, and the pool does not
// count as idle while a session is open.
func TestDBE28PoolStaysOpenWhileASessionIsOpen(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	sess := f.openSession(c.ID)
	f.clk.Advance(PoolIdleTimeout + time.Minute)
	f.barrier()
	f.assertOpen(f.driver.handle(0))
	f.clk.Advance(SessionIdleTimeout)
	testutil.Await(t, f.driver.conn(0).discarded)
	_, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelect1})
	wantCode(t, err, errcode.DatabaseSessionNotFound)
	// Now nothing holds the pool: its own idle timer runs and closes it.
	if err := f.clk.BlockUntilPending(t.Context(), 1+retentionTimers); err != nil {
		t.Fatal(err)
	}
	f.clk.Advance(PoolIdleTimeout)
	awaitClosed(t, f.driver.handle(0))
}

// A session that is used stays open past the idle limit.
func TestSessionUseRestartsTheIdleClock(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.clk.Advance(SessionIdleTimeout - time.Minute)
	f.run(sess.ID, sqlSelect1)
	f.clk.Advance(2 * time.Minute) // the first timer fires; the session is only 2 minutes idle
	f.barrier()
	f.run(sess.ID, "SELECT 2")
	select {
	case <-f.driver.conn(0).discarded:
		t.Fatal("a session in use was closed as idle")
	default:
	}
}

// A statement that runs longer than the idle limit does not idle out its session.
func TestRunningSessionIsNeverIdle(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	block, started := make(chan struct{}), make(chan struct{}, 1)
	f.driver.conn(0).script("SELECT slow", &fakeScript{block: block, started: started})
	done := f.runAsync(sess.ID, "SELECT slow")
	testutil.Await(t, started)
	f.clk.Advance(SessionIdleTimeout + time.Minute)
	f.barrier()
	close(block)
	if out := testutil.Await(t, done); out.err != nil {
		t.Fatalf("the run failed: %v", out.err)
	}
	// The run lasted longer than the idle limit, but the idle clock starts when it
	// ends, not when it began.
	live, ok := f.svc.sessions.get(sess.ID)
	if !ok {
		t.Fatal("the session closed during its run")
	}
	if _, closed := f.svc.closeIfIdle(t.Context(), live); closed {
		t.Fatal("a session that just finished a long statement was closed as idle")
	}
	f.run(sess.ID, sqlSelect1)
}

type runOutcome struct {
	out RunOutput
	err error
}

func (f *fixture) runAsync(sessionID, sql string) <-chan runOutcome {
	out := make(chan runOutcome, 1)
	f.opts.Go("test.run", func(ctx context.Context) error {
		o, err := f.svc.RunQuery(ctx, &RunInput{SessionID: sessionID, WorkspaceID: testWS, SQL: sql})
		out <- runOutcome{o, err}
		return nil
	})
	return out
}

// DB-E02: a vault lock closes every session and cancels its statement.
func TestVaultLockClosesSessionsAndCancelsStatements(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	idle, busy := f.openSession(c.ID), f.openSession(c.ID)
	block, started := make(chan struct{}), make(chan struct{}, 1)
	f.driver.conn(1).script("SELECT slow", &fakeScript{block: block, started: started})
	done := f.runAsync(busy.ID, "SELECT slow")
	testutil.Await(t, started)
	f.vault.Lock()
	testutil.Await(t, f.driver.conn(0).discarded)
	testutil.Await(t, f.driver.conn(1).discarded)
	got := testutil.Await(t, done)
	if got.err != nil || len(got.out.Results) != 1 || got.out.Results[0].Err == nil || got.out.Results[0].Err.Code != errcode.Canceled {
		t.Fatalf("the statement of a locked vault = %+v, %v", got.out, got.err)
	}
	cheapvault.Unlock(t, f.vault)
	_, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: idle.ID, WorkspaceID: testWS, SQL: sqlSelect1})
	wantCode(t, err, errcode.DatabaseSessionNotFound)
}

// While the vault is locked no session RPC works.
func TestSessionRPCsFailWhileLocked(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	f.vault.Lock()
	_, err := f.svc.OpenSession(t.Context(), c.ID, testWS)
	wantCode(t, err, errcode.FailedPrecondition)
	_, err = f.svc.RunQuery(t.Context(), &RunInput{SessionID: "x", WorkspaceID: testWS, SQL: sqlSelect1})
	wantCode(t, err, errcode.FailedPrecondition)
	_, err = f.svc.ListHistory(t.Context(), c.ID, testWS, "", 10)
	wantCode(t, err, errcode.FailedPrecondition)
}

// Close closes the sessions and waits for their tasks, leaving nothing running.
func TestCloseStopsSessions(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.openSession(f.sessionConn("a").ID)
	f.svc.Close()
	testutil.Await(t, f.driver.conn(0).discarded)
	_, err := f.svc.OpenSession(t.Context(), "x", testWS)
	if err == nil {
		t.Fatal("a closed service opened a session")
	}
}

func TestOpenSessionFailures(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	_, err := f.svc.OpenSession(t.Context(), "missing", testWS)
	wantCode(t, err, errcode.DatabaseNotFound)
	f.driver.mu.Lock()
	f.driver.connErr = errcode.New(errcode.DatabaseUnreachable, "down")
	f.driver.mu.Unlock()
	_, err = f.svc.OpenSession(t.Context(), c.ID, testWS)
	wantCode(t, err, errcode.DatabaseUnreachable)
	// The failed attempt gave its place back.
	f.driver.mu.Lock()
	f.driver.connErr = nil
	f.driver.mu.Unlock()
	for range MaxSessionsPerConnection {
		f.openSession(c.ID)
	}
}
