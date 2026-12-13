package database

import (
	"context"
	"errors"
	"log/slog"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"
	"github.com/google/go-cmp/cmp/cmpopts"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
)

func ignoreFull() cmp.Option { return cmpopts.IgnoreUnexported(Value{}) }

func intRows(n int) [][]Value {
	rows := make([][]Value, n)
	for i := range rows {
		rows[i] = []Value{{Kind: KindInt, Int: int64(i)}}
	}
	return rows
}

func (f *fixture) scripted(sql string, s *fakeScript) { f.driver.conn(0).script(sql, s) }

// DB-12, DB-E06: the first page has the asked rows, FetchPage continues, the last
// page says nothing more follows, and the page size is clamped.
func TestDBE06PagingContinuesFromTheFirstPage(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelectN, &fakeScript{cols: []ResultColumn{{Name: "n"}}, rows: intRows(1203)})
	out, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelectN, PageRows: 500})
	if err != nil || len(out.Results) != 1 {
		t.Fatalf("RunQuery = %+v, %v", out, err)
	}
	res := out.Results[0]
	if len(res.Rows) != 500 || !res.HasMore || out.QueryID == "" {
		t.Fatalf("first page: %d rows, more %v, query %q", len(res.Rows), res.HasMore, out.QueryID)
	}
	f.wantPage(sess.ID, out.QueryID, 500, 500, true)
	f.wantPage(sess.ID, out.QueryID, 1000, 203, false)
	_, err = f.svc.FetchPage(t.Context(), sess.ID, testWS, out.QueryID, 500)
	wantCode(t, err, errcode.DatabaseCursorExpired)
}

// wantPage fetches a page and checks where it starts, how many rows it has and
// whether more follow.
func (f *fixture) wantPage(sessionID, queryID string, first int64, rows int, more bool) {
	f.t.Helper()
	page, err := f.svc.FetchPage(f.t.Context(), sessionID, testWS, queryID, 500)
	if err != nil || len(page.Rows) != rows || page.Rows[0][0].Int != first || page.HasMore != more {
		f.t.Fatalf("page = %d rows from %d, more %v (%v), want %d from %d, more %v", len(page.Rows), page.Rows[0][0].Int, page.HasMore, err, rows, first, more)
	}
}

func TestPageSizeIsClamped(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelectN, &fakeScript{cols: []ResultColumn{{Name: "n"}}, rows: intRows(MaxPageRows + 100)})
	for _, tc := range []struct{ ask, want int }{{0, DefaultPageRows}, {-5, DefaultPageRows}, {1 << 30, MaxPageRows}, {7, 7}} {
		out, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelectN, PageRows: tc.ask})
		if err != nil || len(out.Results[0].Rows) != tc.want {
			t.Fatalf("PageRows %d gave %d rows (%v), want %d", tc.ask, len(out.Results[0].Rows), err, tc.want)
		}
	}
}

// A page ends at MaxPageBytes however few rows it holds.
func TestPageEndsAtTheByteLimit(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	big := strings.Repeat("x", MaxCellBytes)
	rows := make([][]Value, 1000)
	for i := range rows {
		rows[i] = []Value{{Kind: KindText, Text: big}}
	}
	f.scripted("SELECT big", &fakeScript{cols: []ResultColumn{{Name: "t"}}, rows: rows})
	out := f.run(sess.ID, "SELECT big")
	res := out.Results[0]
	if len(res.Rows) >= 500 || len(res.Rows) < MaxPageBytes/(MaxCellBytes+16) || !res.HasMore {
		t.Fatalf("a byte-heavy page held %d rows, more %v", len(res.Rows), res.HasMore)
	}
}

// DB-03: no timeout by default; the statement runs under a context with no
// deadline.
func TestUserQueriesHaveNoDeadline(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.run(sess.ID, sqlSelect1)
	if len(f.driver.conn(0).executed()) != 1 {
		t.Fatal("the statement did not run")
	}
	// The fake would have returned a deadline error; this also pins the contract
	// that RunQuery does not wrap the statement in a timeout.
	f.driver.conn(0).script("SELECT 2", &fakeScript{})
	f.run(sess.ID, "SELECT 2")
}

// A run with several statements returns one result each, stops at the first
// failure and runs every statement as typed, never wrapped.
func TestMultipleStatementsReturnOneResultEach(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted("SELECT 2", &fakeScript{cols: []ResultColumn{{Name: "b"}}, rows: intRows(3)})
	f.scripted("boom", &fakeScript{err: newQueryError(errcode.DatabaseQueryFailed, "42601", "syntax error near x", 7, &Spec{})})
	out := f.run(sess.ID, "SELECT 1; SELECT 2; boom; SELECT 4")
	if len(out.Results) != 3 {
		t.Fatalf("%d results, want 3 (the run stops at the failure)", len(out.Results))
	}
	if got := f.driver.conn(0).executed(); !cmp.Equal(got, []string{sqlSelect1, "SELECT 2", "boom"}) {
		t.Fatalf("executed %v", got)
	}
	last := out.Results[2]
	if last.Err == nil || last.Err.Code != errcode.DatabaseQueryFailed || last.Err.SQLState != "42601" || last.Err.Position != 7 {
		t.Fatalf("failure = %+v", last.Err)
	}
	if out.Results[0].Index != 0 || out.Results[1].Index != 1 || out.Results[1].StartOffset != 10 {
		t.Fatalf("results = %+v", out.Results)
	}
}

// A statement that is not the last of its run returns one page and says rows were
// cut; only the last result keeps a cursor.
func TestEarlierResultsAreCutNotSilentlyShort(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelect1, &fakeScript{cols: []ResultColumn{{Name: "a"}}, rows: intRows(30)})
	f.scripted("SELECT 2", &fakeScript{cols: []ResultColumn{{Name: "b"}}, rows: intRows(30)})
	out, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlTwo, PageRows: 10})
	if err != nil {
		t.Fatal(err)
	}
	first, second := out.Results[0], out.Results[1]
	if !first.Cut || first.HasMore || len(first.Rows) != 10 {
		t.Fatalf("first = cut %v more %v rows %d", first.Cut, first.HasMore, len(first.Rows))
	}
	if second.Cut || !second.HasMore || out.QueryID == "" {
		t.Fatalf("second = cut %v more %v, query %q", second.Cut, second.HasMore, out.QueryID)
	}
}

// A statement with several result sets (MySQL CALL) returns one result each.
func TestMultiResultStatement(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlCall, &fakeScript{
		cols: []ResultColumn{{Name: "a"}}, rows: intRows(2),
		sets: []fakeScript{{cols: []ResultColumn{{Name: "b"}}, rows: intRows(1), done: Done{RowsAffected: 5, HasRowsAffected: true, Notices: []string{"n"}}}},
	})
	out := f.run(sess.ID, sqlCall)
	if len(out.Results) != 2 || out.Results[0].Columns[0].Name != "a" || out.Results[1].Columns[0].Name != "b" || len(out.Results[1].Rows) != 1 {
		t.Fatalf("results = %+v", out.Results)
	}
	if out.Results[0].Index != 0 || out.Results[1].Index != 1 {
		t.Fatal("result sets are not numbered in order")
	}
	if last := out.Results[1]; !last.HasRowsAffected || last.RowsAffected != 5 || len(last.Notices) != 1 {
		t.Fatalf("the done report is on the last set: %+v", last)
	}
}

// connWith saves a connection of the fake driver with a label and the toggle.
func (f *fixture) connWith(name, label string, warn bool) Connection {
	f.t.Helper()
	c := pgConn(name)
	c.EnvLabel, c.WarnBeforeProdWrites = label, warn
	return f.saveWithPassword(&c)
}

// tryRun opens a session on conn and runs sql in it.
func (f *fixture) tryRun(conn *Connection, sql string, ack bool) (RunOutput, error) {
	f.t.Helper()
	sess := f.openSession(conn.ID)
	defer func() {
		if err := f.svc.CloseSession(f.t.Context(), sess.ID, testWS); err != nil {
			f.t.Errorf("CloseSession: %v", err)
		}
	}()
	return f.svc.RunQuery(f.t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sql, Acknowledged: ack})
}

// wantWarning checks that sql on conn is refused unless acknowledged.
func (f *fixture) wantWarning(conn *Connection, sql string, refused bool) {
	f.t.Helper()
	_, err := f.tryRun(conn, sql, false)
	if got := errcode.CodeOf(err) == errcode.DatabaseWarningRequired; got != refused {
		f.t.Errorf("%s %q without acknowledgement = %v, want refused %v", conn.Name, sql, err, refused)
	}
	if !refused && err != nil {
		f.t.Errorf("%s %q = %v", conn.Name, sql, err)
	}
	if _, err := f.tryRun(conn, sql, true); err != nil {
		f.t.Errorf("%s %q acknowledged = %v", conn.Name, sql, err)
	}
}

// DB-E08: a write on a prod connection with the warning on needs the
// acknowledgement; with the toggle off or on a dev connection it does not; an
// unknown label counts as prod; and the user can always write once
// acknowledged.
func TestDBE08ProdWarning(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	prod, custom := f.connWith("prod", labelProd, true), f.connWith("custom", "something-else", true)
	quiet, dev := f.connWith("quiet", labelProd, false), f.connWith("dev", labelDev, true)
	writes := []string{"INSERT INTO t VALUES (1)", "CREATE VIEW v AS SELECT 1", sqlCall, "SELECT 1 INTO t", "SELECT 1; DELETE FROM t WHERE a = 1"}
	for _, sql := range writes {
		f.wantWarning(&prod, sql, true)
		f.wantWarning(&custom, sql, true)
		f.wantWarning(&quiet, sql, false)
		f.wantWarning(&dev, sql, false)
	}
	for _, sql := range []string{sqlSelect1, sqlBegin, sqlSetPath, sqlCommit} {
		f.wantWarning(&prod, sql, false)
	}
}

// A refused run executes nothing at all, not even its first statement.
func TestDBE08RefusedRunExecutesNothing(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	prod := f.connWith("prod", labelProd, true)
	sess := f.openSession(prod.ID)
	_, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: "SELECT 1; DROP TABLE t"})
	wantCode(t, err, errcode.DatabaseWarningRequired)
	if got := f.driver.conn(0).executed(); len(got) != 0 {
		t.Fatalf("a refused run executed %v", got)
	}
}

// UPDATE and DELETE without WHERE come back as warnings and still run.
func TestDBE08NoWhereWarnings(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	dev := f.connWith("dev", labelDev, true)
	out, err := f.tryRun(&dev, "UPDATE t SET a = 1; DELETE FROM t WHERE a = 1", false)
	if err != nil || !cmp.Equal(out.Results[0].Warnings, []classify.Warning{classify.WarnNoWhere}) || out.Results[1].Warnings != nil {
		t.Fatalf("warnings = %+v, %v", out, err)
	}
}

func TestRunQueryRejectsBadSQL(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	for name, sql := range map[string]string{
		"too large":      strings.Repeat("a", MaxSQLBytes+1),
		"too many":       strings.Repeat("SELECT 1;", MaxStatements+1),
		"blank":          "",
		"only a comment": "-- nothing",
	} {
		_, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sql})
		if err == nil {
			t.Errorf("%s: accepted", name)
		}
	}
	if len(f.driver.conn(0).executed()) != 0 {
		t.Fatal("a rejected SQL reached the server")
	}
	_, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: strings.Repeat("a", MaxSQLBytes+1)})
	wantCode(t, err, errcode.DatabaseSQLTooLarge)
}

// DB-E07: CancelQuery stops a running statement and reports whether there was
// one; the session stays usable; a second statement is refused while one runs.
func TestDBE07CancelStopsTheRunningStatement(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	if cancelled, err := f.svc.CancelQuery(t.Context(), sess.ID, testWS); err != nil || cancelled {
		t.Fatalf("cancel of an idle session = %v, %v", cancelled, err)
	}
	block, started := make(chan struct{}), make(chan struct{}, 1)
	f.scripted("SELECT sleep", &fakeScript{block: block, started: started})
	done := f.runAsync(sess.ID, "SELECT sleep")
	testutil.Await(t, started)
	_, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelect1})
	wantCode(t, err, errcode.DatabaseSessionBusy)
	info, err := f.svc.TransactionState(t.Context(), sess.ID, testWS)
	if err != nil || !info.Running {
		t.Fatalf("TransactionState while running = %+v, %v", info, err)
	}
	if cancelled, err := f.svc.CancelQuery(t.Context(), sess.ID, testWS); err != nil || !cancelled {
		t.Fatalf("cancel = %v, %v", cancelled, err)
	}
	got := testutil.Await(t, done)
	if got.err != nil || got.out.Results[0].Err == nil || got.out.Results[0].Err.Code != errcode.Canceled {
		t.Fatalf("canceled run = %+v, %v", got.out, got.err)
	}
	f.run(sess.ID, sqlSelect1)
}

// DB-E07: closing the tab cancels the statement.
func TestDBE07ClosingTheSessionCancelsTheStatement(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	block, started := make(chan struct{}), make(chan struct{}, 1)
	f.scripted("SELECT sleep", &fakeScript{block: block, started: started})
	done := f.runAsync(sess.ID, "SELECT sleep")
	testutil.Await(t, started)
	if err := f.svc.CloseSession(t.Context(), sess.ID, testWS); err != nil {
		t.Fatal(err)
	}
	got := testutil.Await(t, done)
	if got.out.Results[0].Err == nil || got.out.Results[0].Err.Code != errcode.Canceled {
		t.Fatalf("run after close = %+v", got.out)
	}
	if f.driver.conn(0).cancels == 0 {
		t.Fatal("the connection was never asked to cancel")
	}
	testutil.Await(t, f.driver.conn(0).discarded)
}

// A client that goes away (the RPC context ends) cancels its statement.
func TestRPCContextCancelStopsTheStatement(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	block, started := make(chan struct{}), make(chan struct{}, 1)
	f.scripted("SELECT sleep", &fakeScript{block: block, started: started})
	ctx, cancel := context.WithCancel(t.Context())
	out := make(chan runOutcome, 1)
	f.opts.Go("test.run", func(context.Context) error {
		o, err := f.svc.RunQuery(ctx, &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: "SELECT sleep"})
		out <- runOutcome{o, err}
		return nil
	})
	testutil.Await(t, started)
	cancel()
	got := testutil.Await(t, out)
	if got.out.Results[0].Err == nil || got.out.Results[0].Err.Code != errcode.Canceled {
		t.Fatalf("run = %+v, %v", got.out, got.err)
	}
}

// DB-E06, DB-12: a cursor that nobody fetched from closes after 5 minutes; a
// fetch before that keeps it open.
func TestDBE06CursorExpiresOnTheFakeClock(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelectN, &fakeScript{cols: []ResultColumn{{Name: "n"}}, rows: intRows(50)})
	out, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelectN, PageRows: 10})
	if err != nil {
		t.Fatal(err)
	}
	f.clk.Advance(CursorIdleTimeout - time.Minute)
	if _, err := f.svc.FetchPage(t.Context(), sess.ID, testWS, out.QueryID, 10); err != nil {
		t.Fatalf("a fetch inside the limit: %v", err)
	}
	f.clk.Advance(2 * time.Minute) // the first timer fires; the cursor was used a minute ago
	f.barrier()
	if _, err := f.svc.FetchPage(t.Context(), sess.ID, testWS, out.QueryID, 10); err != nil {
		t.Fatalf("a cursor used 2 minutes ago was closed: %v", err)
	}
	f.clk.Advance(CursorIdleTimeout)
	f.expectCursorGone(sess.ID, out.QueryID)
	f.run(sess.ID, sqlSelect1) // the session itself is fine
}

func (f *fixture) expectCursorGone(sessionID, queryID string) {
	f.t.Helper()
	testutil.Poll(f.t, "the cursor to expire", func() bool {
		_, err := f.svc.FetchPage(f.t.Context(), sessionID, testWS, queryID, 10)
		return errcode.CodeOf(err) == errcode.DatabaseCursorExpired
	})
}

// A newer run replaces the cursor of the older one.
func TestNewRunReplacesTheCursor(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelectN, &fakeScript{cols: []ResultColumn{{Name: "n"}}, rows: intRows(50)})
	first, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelectN, PageRows: 10})
	if err != nil {
		t.Fatal(err)
	}
	f.run(sess.ID, sqlSelect1)
	_, err = f.svc.FetchPage(t.Context(), sess.ID, testWS, first.QueryID, 10)
	wantCode(t, err, errcode.DatabaseCursorExpired)
}

// DB-14: a cell cut at 64 KiB can be read whole, up to 16 MiB, while the session
// keeps it; anything else is cursor_expired.
func TestFetchCellReturnsTheWholeValue(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	whole := strings.Repeat("é", 100*1024)
	cut := textValue(KindText, []byte(whole), PageMode())
	if !cut.Truncated || len(cut.Text) > MaxCellBytes || cut.Len != int64(len(whole)) {
		t.Fatalf("cut value = %d bytes, truncated %v, len %d", len(cut.Text), cut.Truncated, cut.Len)
	}
	f.scripted(sqlSelectT, &fakeScript{cols: []ResultColumn{{Name: "t"}}, rows: [][]Value{{{Kind: KindInt, Int: 1}}, {cut}}})
	out := f.run(sess.ID, sqlSelectT)
	if out.Results[0].Rows[1][0].full != nil {
		t.Fatal("the retained copy travels with the page")
	}
	cell, err := f.svc.FetchCell(t.Context(), sess.ID, testWS, out.QueryID, 0, 1, 0)
	if err != nil || string(cell.Data) != whole || cell.Truncated || cell.Kind != KindText {
		t.Fatalf("FetchCell = %d bytes, truncated %v, %v", len(cell.Data), cell.Truncated, err)
	}
	_, err = f.svc.FetchCell(t.Context(), sess.ID, testWS, out.QueryID, 0, 0, 0)
	wantCode(t, err, errcode.DatabaseCursorExpired) // the small cell was never cut
	f.run(sess.ID, sqlSelect1)
	_, err = f.svc.FetchCell(t.Context(), sess.ID, testWS, out.QueryID, 0, 1, 0)
	wantCode(t, err, errcode.DatabaseCursorExpired) // a newer run dropped it
}

func TestCellStoreEvictsTheOldestAtTheLimit(t *testing.T) {
	t.Parallel()
	var s cellStore
	chunk := make([]byte, MaxRetainedBytes/4)
	for i := range 6 {
		v := Value{Kind: KindText, Len: int64(len(chunk)), full: chunk}
		s.keep(cellKey{"q", 0, int64(i), 0}, &v)
	}
	if _, ok := s.get(cellKey{"q", 0, 0, 0}); ok {
		t.Fatal("the oldest cell survived the limit")
	}
	if _, ok := s.get(cellKey{"q", 0, 5, 0}); !ok {
		t.Fatal("the newest cell was evicted")
	}
	if s.bytes > MaxRetainedBytes {
		t.Fatalf("%d bytes retained", s.bytes)
	}
}

// DB-20 and the baseline: neither the SQL nor a value reaches a log.
func TestNoSQLInLogs(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	var buf testutil.SyncBuffer
	f.opts.Logger = slog.New(slog.NewTextHandler(&buf, &slog.HandlerOptions{Level: slog.LevelDebug}))
	f.svc = f.build()
	c := f.sessionConn("a")
	sess := f.openSession(c.ID)
	leakSQL := "SELECT 'top-secret-literal-7731' AS leak"
	f.scripted(leakSQL, &fakeScript{cols: []ResultColumn{{Name: "leak"}}, rows: [][]Value{{{Kind: KindText, Text: "top-secret-literal-7731"}}}})
	f.driver.conn(0).script("fail top-secret-literal-7731", &fakeScript{err: newQueryError(errcode.DatabaseQueryFailed, "XX000", "top-secret-literal-7731", 0, &Spec{})})
	f.run(sess.ID, leakSQL)
	if out := f.run(sess.ID, "fail top-secret-literal-7731"); out.Results[0].Err == nil {
		t.Fatal("the failing statement did not fail")
	}
	// Make the history write fail (the connection vanishes while the statement
	// runs) so that the service logs about it.
	f.driver.conn(0).script("SELECT 3", &fakeScript{hook: func() {
		if _, err := f.db.ExecContext(t.Context(), `DELETE FROM database_connections WHERE connection_id = ?`, c.ID); err != nil {
			t.Error(err)
		}
	}})
	f.run(sess.ID, "SELECT 3")
	if !strings.Contains(buf.String(), "record database history failed") {
		t.Fatalf("the failing history write was not logged:\n%s", buf.String())
	}
	if strings.Contains(buf.String(), "top-secret-literal-7731") || strings.Contains(buf.String(), "SELECT") {
		t.Fatalf("a log carries SQL or a value:\n%s", buf.String())
	}
}

// A statement classified as DDL tells the hook, whether it succeeds or fails; a
// read does not.
func TestDDLFinishedHook(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	var got []string
	var mu sync.Mutex
	f.opts.OnDDLFinished = func(id string) {
		mu.Lock()
		defer mu.Unlock()
		got = append(got, id)
	}
	f.svc = f.build()
	c := f.sessionConn("a")
	sess := f.openSession(c.ID)
	f.scripted("DROP VIEW bad", &fakeScript{err: newQueryError(errcode.DatabaseQueryFailed, "42P01", "x", 0, &Spec{})})
	f.run(sess.ID, "CREATE VIEW v AS SELECT 1")
	f.run(sess.ID, "DROP VIEW bad")
	f.run(sess.ID, sqlSelect1)
	mu.Lock()
	defer mu.Unlock()
	if !cmp.Equal(got, []string{c.ID, c.ID}) {
		t.Fatalf("hook calls = %v, want two for the two DDL statements", got)
	}
}

// FUG-293: the refusal names why the user is asked, in fixed words the warning dialog
// shows: what the statements are, a missing WHERE, and an untrusted session.
func TestWarningRequiredNamesItsReasons(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	prod := f.connWith("prod", labelProd, true)
	cases := map[string]struct {
		sql  string
		want []string
	}{
		"write":            {"INSERT INTO t VALUES (2)", []string{ReasonWrite}},
		"write no where":   {"DELETE FROM t", []string{ReasonWrite, ReasonNoWhere}},
		"update no where":  {"SELECT 1; UPDATE t SET a = 1", []string{ReasonWrite, ReasonNoWhere}},
		"ddl":              {"CREATE VIEW w AS SELECT 2", []string{ReasonDDL}},
		"unknown":          {sqlCall, []string{ReasonUnknown}},
		"mixed":            {"INSERT INTO t VALUES (2); DROP TABLE t; " + sqlCall, []string{ReasonWrite, ReasonDDL, ReasonUnknown}},
		"where is present": {"DELETE FROM t WHERE a = 1", []string{ReasonWrite}},
	}
	for name, tc := range cases {
		_, err := f.tryRun(&prod, tc.sql, false)
		var warn *WarningRequiredError
		if !errors.As(err, &warn) {
			t.Fatalf("%s: error = %v, want a WarningRequiredError", name, err)
		}
		if diff := cmp.Diff(tc.want, warn.WarningReasons()); diff != "" {
			t.Errorf("%s: reasons (-want +got):\n%s", name, diff)
		}
		if errcode.CodeOf(err) != errcode.DatabaseWarningRequired {
			t.Errorf("%s: code = %s", name, errcode.CodeOf(err))
		}
	}
	g := newFixture(t)
	untrusted := g.connWith("prod", labelProd, true)
	sess := g.openSession(untrusted.ID)
	g.driver.conn(0).setUntrusted(true)
	_, err := g.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelect1})
	var warn *WarningRequiredError
	if !errors.As(err, &warn) || !cmp.Equal(warn.WarningReasons(), []string{ReasonUnknown, ReasonUntrusted}) {
		t.Fatalf("untrusted session: error = %v, want unknown and untrusted", err)
	}
}
