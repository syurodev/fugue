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
	conn.script("SET search_path = x", &fakeScript{hook: func() { conn.setUntrusted(true) }})
	res, err := f.runKinds(sess.ID, sql, false)
	if err != nil || len(res) != 2 || res[1].Err == nil || res[1].Err.Code != errcode.DatabaseWarningRequired {
		t.Fatalf("run = %+v, %v; want the second statement refused", res, err)
	}
	if got := conn.executed(); len(got) != 1 {
		t.Fatalf("executed %v, want only the SET", got)
	}
	// Acknowledged, the same run goes on, as unknown statements.
	conn.setUntrusted(false)
	conn.script("SET search_path = x", &fakeScript{hook: func() { conn.setUntrusted(true) }})
	res, err = f.runKinds(sess.ID, sql, true)
	if err != nil || len(res) != 3 || res[2].Kind != classify.Unknown || res[2].Err != nil {
		t.Fatalf("acknowledged run = %+v, %v", res, err)
	}
}

// After a statement that may change how the server reads SQL, the view of the
// session is read again before the next run; when that fails, nothing is trusted.
func TestStatementThatAltersTheSessionRefreshesItsState(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	dev := f.connWith("dev", labelDev, true)
	sess := f.openSession(dev.ID)
	conn := f.driver.conn(0)
	if _, err := f.runKinds(sess.ID, sqlSelect1, false); err != nil {
		t.Fatal(err)
	}
	if conn.refreshes != 0 {
		t.Fatalf("a read refreshed the session %d times", conn.refreshes)
	}
	if _, err := f.runKinds(sess.ID, "SET @a = 1", false); err != nil || conn.refreshes != 0 {
		t.Fatalf("a session-scoped SET refreshed %d times (%v)", conn.refreshes, err)
	}
	if _, err := f.runKinds(sess.ID, "CALL p()", false); err != nil {
		t.Fatal(err)
	}
	conn.refreshErr = errRefresh
	res, err := f.runKinds(sess.ID, sqlSelect1, false)
	if err != nil || conn.refreshes == 0 || res[0].Kind != classify.Unknown {
		t.Fatalf("after CALL: %+v, %v, refreshes %d; want a refresh and an unknown statement", res, err, conn.refreshes)
	}
	conn.refreshErr = nil
	if res, err = f.runKinds(sess.ID, sqlSelect1, false); err != nil || res[0].Kind != classify.Read {
		t.Fatalf("recovered = %+v, %v; want read without a warning", res, err)
	}
}
