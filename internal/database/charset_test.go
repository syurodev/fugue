package database

import (
	"errors"
	"testing"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

var errRefresh = errors.New("refresh failed")

func (f *fixture) runKinds(sess, sql string, ack bool) ([]Result, error) {
	f.t.Helper()
	out, err := f.svc.RunQuery(f.t.Context(), &RunInput{SessionID: sess, WorkspaceID: testWS, SQL: sql, Acknowledged: ack})
	return out.Results, err
}

// FUG-310: a session that does not read SQL as UTF-8 makes every statement
// unknown, so a read never counts as one and a prod connection asks first.
func TestUntrustedSessionRunsEveryStatementAsUnknown(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	prod := f.connWith("prod", labelProd, true)
	sess := f.openSession(prod.ID)
	conn := f.driver.conn(0)
	conn.setUntrusted(true)
	_, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelect1})
	wantCode(t, err, errcode.DatabaseWarningRequired)
	if got := conn.executed(); len(got) != 0 {
		t.Fatalf("a refused run executed %v", got)
	}
	res, err := f.runKinds(sess.ID, sqlSelect1, true)
	if err != nil || res[0].Kind != classify.Unknown {
		t.Fatalf("acknowledged run = %+v, %v; want unknown", res, err)
	}
	conn.setUntrusted(false)
	if res, err = f.runKinds(sess.ID, sqlSelect1, false); err != nil || res[0].Kind != classify.Read {
		t.Fatalf("trusted run = %+v, %v; want read without a warning", res, err)
	}
}

// A statement of the run that makes the session untrusted (here: SET, which
// classifies as session-scoped on PostgreSQL) stops the statements after it that
// would now need the warning, and the ones before it have run.
func TestRunStopsWhenAnEarlierStatementMakesTheSessionUntrusted(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	prod := f.connWith("prod", labelProd, true)
	sess := f.openSession(prod.ID)
	conn := f.driver.conn(0)
	sql := "SET search_path = x; " + sqlSelect1 + "; " + sqlSelect1
	conn.script(sqlSetPath, &fakeScript{hook: func() { conn.setUntrusted(true) }})
	res, err := f.runKinds(sess.ID, sql, false)
	if err != nil || len(res) != 2 || res[1].Err == nil || res[1].Err.Code != errcode.DatabaseWarningRequired {
		t.Fatalf("run = %+v, %v; want the second statement refused", res, err)
	}
	if got := conn.executed(); len(got) != 1 {
		t.Fatalf("executed %v, want only the SET", got)
	}
	// Acknowledged, the same run goes on, as unknown statements.
	conn.setUntrusted(false)
	conn.script(sqlSetPath, &fakeScript{hook: func() { conn.setUntrusted(true) }})
	res, err = f.runKinds(sess.ID, sql, true)
	if err != nil || len(res) != 3 || res[2].Kind != classify.Unknown || res[2].Err != nil {
		t.Fatalf("acknowledged run = %+v, %v", res, err)
	}
}

// After a statement that may change how the server reads SQL (on MySQL: every SET,
// and any unknown statement), the view of the session is read again before the
// next run; when that fails, nothing is trusted. PostgreSQL pushes its settings,
// so nothing is read again there.
func TestStatementThatAltersTheSessionRefreshesItsState(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	dev := f.myConnWith("dev", labelDev)
	sess := f.openSession(dev.ID)
	conn := f.driver.conn(0)
	if _, err := f.runKinds(sess.ID, sqlSelect1, false); err != nil || conn.refreshes != 0 {
		t.Fatalf("a read refreshed the session %d times (%v)", conn.refreshes, err)
	}
	for i, sql := range []string{"SET @a = 1", `SET "character_set_client" = latin1`, sqlCall} {
		if _, err := f.runKinds(sess.ID, sql, false); err != nil {
			t.Fatal(err)
		}
		if _, err := f.runKinds(sess.ID, sqlSelect1, false); err != nil || conn.refreshes != i+1 {
			t.Fatalf("after %q: %d refreshes, %v; want %d", sql, conn.refreshes, err, i+1)
		}
	}
	if _, err := f.runKinds(sess.ID, sqlCall, false); err != nil {
		t.Fatal(err)
	}
	conn.refreshErr = errRefresh
	res, err := f.runKinds(sess.ID, sqlSelect1, false)
	if err != nil || res[0].Kind != classify.Unknown {
		t.Fatalf("after a failed refresh: %+v, %v; want an unknown statement", res, err)
	}
	conn.refreshErr = nil
	if res, err = f.runKinds(sess.ID, sqlSelect1, false); err != nil || res[0].Kind != classify.Read {
		t.Fatalf("recovered: %+v, %v", res, err)
	}
}

func TestPostgresNeverReadsItsStateAgain(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	dev := f.connWith("dev", labelDev, true)
	sess := f.openSession(dev.ID)
	for _, sql := range []string{sqlSetPath, sqlCall, sqlSelect1} {
		if _, err := f.runKinds(sess.ID, sql, false); err != nil {
			t.Fatal(err)
		}
	}
	if n := f.driver.conn(0).refreshes; n != 0 {
		t.Fatalf("refreshes = %d", n)
	}
}

const sqlStateQuery = "SELECT @@SESSION.character_set_client, @@SESSION.sql_mode"

func textCell(s string) Value { return Value{Kind: KindText, Text: s, Len: int64(len(s))} }

// loadMySQLState trusts only a UTF-8 client charset, reads NO_BACKSLASH_ESCAPES
// from the same row, and knows nothing after a failure.
func TestLoadMySQLState(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name    string
		script  fakeScript
		trusted bool
		noSlash bool
		fails   bool
	}{
		{"utf8mb4", fakeScript{rows: [][]Value{{textCell("utf8mb4"), textCell("ANSI_QUOTES")}}}, true, false, false},
		{"utf8mb3", fakeScript{rows: [][]Value{{textCell("utf8mb3"), textCell("NO_BACKSLASH_ESCAPES,X")}}}, true, true, false},
		{"latin1", fakeScript{rows: [][]Value{{textCell("latin1"), textCell("")}}}, false, false, false},
		{"no row", fakeScript{}, false, false, false},
		{"error", fakeScript{err: errRefresh}, false, false, true},
	} {
		c := newFakeConn()
		s := tc.script
		s.cols = []ResultColumn{{Name: "a"}, {Name: "b"}}
		c.script(sqlStateQuery, &s)
		st, err := loadMySQLState(t.Context(), c)
		if (err != nil) != tc.fails || st.trusted() != tc.trusted || st.noBackslashEsc != tc.noSlash {
			t.Errorf("%s: %+v, %v", tc.name, st, err)
		}
	}
}

// The count runs the user's filter on a connection of its own: when that one does
// not read SQL as UTF-8 the count is refused and nothing runs on it.
func TestCountRefusesAnUntrustedCountConnection(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	s, ok := f.svc.sessions.get(sess.ID)
	if !ok {
		t.Fatal("no session")
	}
	side := newFakeConn()
	side.setUntrusted(true)
	if _, err := countOn(t.Context(), s, side, "SELECT COUNT(*) FROM t"); errcode.CodeOf(err) != errcode.DatabaseInvalidFilter {
		t.Fatalf("countOn = %v", err)
	}
	if got := side.executed(); len(got) != 0 {
		t.Fatalf("an untrusted count connection executed %v", got)
	}
	side.setUntrusted(false)
	if out, err := countOn(t.Context(), s, side, "SELECT COUNT(*) FROM t"); err != nil || out.Err != nil || out.Rows != 1 {
		t.Fatalf("countOn on a trusted connection = %+v, %v", out, err)
	}
}

const (
	sqlCall    = "CALL p()"
	sqlSetPath = "SET search_path = x"
)
