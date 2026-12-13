package database

import (
	"context"
	"testing"
)

// FUG-305: DDL that runs inside a DO block is invisible to the classifier (the
// statement is unknown), and it must still drop the cached catalog.
func TestUnknownStatementInvalidatesTheCatalog(t *testing.T) {
	t.Parallel()
	livePG(t, func(l *catalogLive) {
		schema := l.schema("doblock")
		quoted := quotePG(schema)
		l.cleanup("DROP SCHEMA IF EXISTS " + quoted + " CASCADE")
		l.admin.exec("CREATE SCHEMA " + quoted)
		l.admin.exec("CREATE TABLE " + quoted + ".before (id int)")
		id := l.save(itUser)
		ctx := t.Context()
		before, err := l.f.svc.ListObjects(ctx, id, "", "", schema)
		if err != nil || objectNames(before)["before"] != KindTable {
			t.Fatalf("ListObjects = %+v, %v", before, err)
		}
		info, err := l.f.svc.OpenSession(ctx, id, testWS)
		if err != nil {
			t.Fatal(err)
		}
		lv := &live{t: t, f: l.f, srv: l.srv}
		lv.run(info.ID, "DO $$ BEGIN CREATE TABLE "+quoted+".made_in_do (id int); END $$")
		after, err := l.f.svc.ListObjects(ctx, id, "", "", schema)
		if err != nil || objectNames(after)["made_in_do"] != KindTable {
			t.Fatalf("the table made in the DO block is not listed: %+v, %v", objectNames(after), err)
		}
	})
}

// FUG-305: over TLS, a result cut by a following statement must not kill the
// session: its open transaction survives. A temporary table lives only on the
// session's own connection, so reading it proves the connection is the same.
func TestMySQLCutLongResultOverTLSKeepsTheTransaction(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EngineMySQL {
			continue
		}
		l := newLive(t, srv)
		if l.conn.SSL.Mode != SSLRequire {
			t.Fatalf("the connection is not over TLS: %+v", l.conn.SSL)
		}
		sess := l.session()
		table := "fug305_tx" // temporary: private to the session
		l.run(sess, "CREATE TEMPORARY TABLE "+table+" (a int)")
		l.run(sess, "BEGIN")
		l.run(sess, "INSERT INTO "+table+" VALUES (1)")
		long := "SELECT REPEAT('x', 1048576) AS v FROM (" + l.series(600) + ") s"
		l.runPaged(sess, long+"; SELECT 1")
		if got := l.scalar(sess, "SELECT COUNT(*) FROM "+table); got.Int != 1 {
			t.Fatalf("the transaction's row count = %d, want 1", got.Int)
		}
		l.run(sess, "ROLLBACK")
		if got := l.scalar(sess, "SELECT COUNT(*) FROM "+table); got.Int != 0 {
			t.Fatalf("after ROLLBACK the table holds %d rows, want 0", got.Int)
		}
	}
}

// runPaged runs sql with pages of ten rows and fails the test on any failed result.
func (l *live) runPaged(sess, sql string) {
	l.t.Helper()
	out, err := l.f.svc.RunQuery(context.WithoutCancel(l.t.Context()), &RunInput{SessionID: sess, WorkspaceID: testWS, SQL: sql, PageRows: 10})
	if err != nil {
		l.t.Fatal(err)
	}
	for i := range out.Results {
		if e := out.Results[i].Err; e != nil {
			l.t.Fatalf("result %d failed: %s %q", i, e.Code, e.Message)
		}
	}
}
