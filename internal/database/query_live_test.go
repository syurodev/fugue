package database

import (
	"context"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil"
)

// live is a service over a real server with one saved connection.
type live struct {
	t    *testing.T
	f    *fixture
	srv  liveServer
	conn Connection
}

func newLive(t *testing.T, srv liveServer) *live {
	t.Helper()
	f := liveFixture(t)
	c := srv.conn()
	saved, err := f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(itPhrase)}})
	if err != nil {
		t.Fatalf("Save: %v", err)
	}
	return &live{t: t, f: f, srv: srv, conn: saved}
}

func (l *live) session() string {
	l.t.Helper()
	info, err := l.f.svc.OpenSession(l.t.Context(), l.conn.ID, testWS)
	if err != nil {
		l.t.Fatalf("OpenSession: %v", err)
	}
	return info.ID
}

// run runs sql and fails the test on any error or failed statement.
func (l *live) run(sess, sql string) RunOutput {
	l.t.Helper()
	out, err := l.f.svc.RunQuery(context.WithoutCancel(l.t.Context()), &RunInput{SessionID: sess, WorkspaceID: testWS, SQL: sql})
	if err != nil {
		l.t.Fatalf("RunQuery(%q): %v", sql, err)
	}
	for i := range out.Results {
		if e := out.Results[i].Err; e != nil {
			l.t.Fatalf("%q failed: %s %s %q", sql, e.Code, e.SQLState, e.Message)
		}
	}
	return out
}

// series is a query of the numbers 1..n as column g, on either engine. MySQL's
// recursive CTE depth is capped, so it is built from digits.
func (l *live) series(n int) string {
	if l.pg() {
		return "SELECT g FROM generate_series(1, " + strconv.Itoa(n) + ") AS g"
	}
	digits := "(SELECT 0 AS i UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9)"
	return "SELECT a.i + 10 * b.i + 100 * c.i + 1000 * d.i + 1 AS g FROM " + digits + " a, " + digits + " b, " + digits + " c, " + digits + " d WHERE a.i + 10 * b.i + 100 * c.i + 1000 * d.i < " + strconv.Itoa(n) + " ORDER BY g"
}

func (l *live) pg() bool { return l.srv.engine == EnginePostgres }

// scalar runs a query and returns the first cell of the first row.
func (l *live) scalar(sess, sql string) Value {
	l.t.Helper()
	out := l.run(sess, sql)
	rows := out.Results[len(out.Results)-1].Rows
	if len(rows) == 0 || len(rows[0]) == 0 {
		l.t.Fatalf("%q returned no cell", sql)
	}
	return rows[0][0]
}

func textOf(kind ValueKind, s string) Value { return Value{Kind: kind, Text: s, Len: int64(len(s))} }

// golden is a query of every value type of an engine with what it must return.
type golden struct {
	setup string
	sql   string
	names []string
	want  []Value
}

func pgGolden() golden {
	return golden{
		setup: "SET TIME ZONE 'UTC'",
		sql: `SELECT NULL::int AS n, true AS b, 42::int4 AS i, 9007199254740993::int8 AS big, -7::int2 AS neg,
			12.340::numeric(10,3) AS d, 1.5::float8 AS f, 'héllo'::text AS t, '\xdeadbeef'::bytea AS bin,
			DATE '2026-12-13' AS dt, TIME '10:20:30' AS tm, TIMESTAMPTZ '2026-12-13 10:20:30+07' AS ts,
			TIMESTAMP '2026-12-13 10:20:30' AS tsn, '{"a": 1}'::jsonb AS j, ARRAY[1,2]::int[] AS arr,
			'a'::char(3) AS ch, '3 days'::interval AS iv, '[1,5)'::int4range AS rng`,
		names: []string{"n", "b", "i", "big", "neg", "d", "f", "t", "bin", "dt", "tm", "ts", "tsn", "j", "arr", "ch", "iv", "rng"},
		want: []Value{
			{},
			{Kind: KindBool, Bool: true},
			{Kind: KindInt, Int: 42},
			{Kind: KindBigInt, Text: "9007199254740993"},
			{Kind: KindInt, Int: -7},
			textOf(KindDecimal, "12.340"), textOf(KindFloat, "1.5"), textOf(KindText, "héllo"),
			{Kind: KindBinary, Text: "deadbeef", Len: 4},
			textOf(KindDate, "2026-12-13"), textOf(KindTime, "10:20:30"), textOf(KindTimestamp, "2026-12-13 03:20:30+00"),
			textOf(KindTimestamp, "2026-12-13 10:20:30"), textOf(KindJSON, `{"a": 1}`), textOf(KindOther, "{1,2}"),
			textOf(KindText, "a  "), textOf(KindOther, "3 days"), textOf(KindOther, "[1,5)"),
		},
	}
}

func myGolden() golden {
	return golden{
		sql: `SELECT NULL AS n, 42 AS i, 9007199254740993 AS big, -7 AS neg, CAST(12.340 AS DECIMAL(10,3)) AS d,
			CAST(1.5 AS DOUBLE) AS f, 'héllo' AS t, X'DEADBEEF' AS bin, DATE '2026-12-13' AS dt, TIME '10:20:30' AS tm,
			CAST('2026-12-13 10:20:30' AS DATETIME) AS dtm, JSON_OBJECT('a', 1) AS j,
			CAST(18446744073709551615 AS UNSIGNED) AS ubig, CAST('a' AS CHAR(3)) AS ch`,
		names: []string{"n", "i", "big", "neg", "d", "f", "t", "bin", "dt", "tm", "dtm", "j", "ubig", "ch"},
		want: []Value{
			{},
			{Kind: KindInt, Int: 42},
			{Kind: KindBigInt, Text: "9007199254740993"},
			{Kind: KindInt, Int: -7},
			textOf(KindDecimal, "12.340"), textOf(KindFloat, "1.5"), textOf(KindText, "héllo"),
			{Kind: KindBinary, Text: "deadbeef", Len: 4},
			textOf(KindDate, "2026-12-13"), textOf(KindTime, "10:20:30"), textOf(KindTimestamp, "2026-12-13 10:20:30"),
			textOf(KindJSON, `{"a": 1}`), textOf(KindBigInt, "18446744073709551615"), textOf(KindText, "a"),
		},
	}
}

// checkGolden runs the engine's golden query and compares columns and values.
func (l *live) checkGolden() {
	l.t.Helper()
	sess := l.session()
	g := myGolden()
	if l.pg() {
		g = pgGolden()
		l.run(sess, g.setup)
	}
	res := l.run(sess, g.sql).Results[0]
	names := make([]string, len(res.Columns))
	for i := range res.Columns {
		names[i] = res.Columns[i].Name
	}
	if diff := cmp.Diff(g.names, names); diff != "" {
		l.t.Fatalf("columns (-want +got):\n%s", diff)
	}
	got := res.Rows[0]
	if j := slices.Index(g.names, "j"); !l.pg() && got[j].Kind == KindText && got[j].Text == `{"a": 1}` {
		got[j].Kind = KindJSON // MariaDB stores JSON as text
	}
	if diff := cmp.Diff(g.want, got, ignoreFull()); diff != "" {
		l.t.Fatalf("values (-want +got):\n%s", diff)
	}
	if res.Columns[0].TypeName == "" || res.Columns[2].TypeName == "" {
		l.t.Fatalf("native types missing: %+v", res.Columns)
	}
}

// DB-E06: every value type, on both engines (DB-14).
func TestDBE06LiveValueEncodingGolden(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			newLive(t, srv).checkGolden()
		})
	}
}

// checkTextCell runs a query of a 200,000-byte text and checks the cut and
// FetchCell.
func (l *live) checkTextCell(sess string) {
	l.t.Helper()
	out := l.run(sess, "SELECT repeat('é', 100000) AS t")
	cell := out.Results[0].Rows[0][0]
	if !cell.Truncated || len(cell.Text) > MaxCellBytes || cell.Len != 200000 || !strings.HasPrefix(cell.Text, "ééé") {
		l.t.Fatalf("text cell = %d bytes, truncated %v, len %d", len(cell.Text), cell.Truncated, cell.Len)
	}
	full, err := l.f.svc.FetchCell(l.t.Context(), sess, testWS, out.QueryID, 0, 0, 0)
	if err != nil || string(full.Data) != strings.Repeat("é", 100000) || full.Truncated {
		l.t.Fatalf("FetchCell = %d bytes, %v", len(full.Data), err)
	}
}

// checkBinaryCell does the same for a 200-byte binary: a 64-byte preview.
func (l *live) checkBinaryCell(sess string) {
	l.t.Helper()
	sql := "SELECT CAST(repeat('a', 200) AS BINARY) AS b"
	if l.pg() {
		sql = "SELECT decode(repeat('ab', 200), 'hex') AS b"
	}
	bin := l.run(sess, sql)
	b := bin.Results[0].Rows[0][0]
	if b.Kind != KindBinary || len(b.Text) != 2*BinaryPreviewBytes || b.Len != 200 || !b.Truncated {
		l.t.Fatalf("binary cell = %d hex chars, len %d, truncated %v", len(b.Text), b.Len, b.Truncated)
	}
	whole, err := l.f.svc.FetchCell(l.t.Context(), sess, testWS, bin.QueryID, 0, 0, 0)
	if err != nil || len(whole.Data) != 200 {
		l.t.Fatalf("binary FetchCell = %d bytes, %v", len(whole.Data), err)
	}
}

// DB-14: text is cut at 64 KiB with the flag and the full length, FetchCell
// returns the whole value, and a binary cell is a 64-byte preview.
func TestDBE06LiveLargeCells(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			sess := l.session()
			l.checkTextCell(sess)
			l.checkBinaryCell(sess)
		})
	}
}

// DB-12, DB-E06: paging over a real cursor.
func TestDBE06LivePaging(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			sess := l.session()
			out := l.run(sess, l.series(1203))
			if first := out.Results[0]; len(first.Rows) != DefaultPageRows || !first.HasMore || first.Columns[0].Name != "g" {
				t.Fatalf("first page = %d rows, more %v", len(first.Rows), first.HasMore)
			}
			if total := l.drain(sess, &out); total != 1203 {
				t.Fatalf("%d rows in all", total)
			}
			if v := l.scalar(sess, sqlSelect1); v.Int != 1 {
				t.Fatal("the session is not usable after its cursor ended")
			}
		})
	}
}

// drain fetches the pages after the first of a run and returns the rows in all.
func (l *live) drain(sess string, out *RunOutput) int {
	l.t.Helper()
	total, more := len(out.Results[0].Rows), out.Results[0].HasMore
	for more {
		page, err := l.f.svc.FetchPage(l.t.Context(), sess, testWS, out.QueryID, 500)
		if err != nil || page.Err != nil {
			l.t.Fatalf("FetchPage: %v %+v", err, page.Err)
		}
		if page.Rows[0][0].Int != int64(total+1) {
			l.t.Fatalf("a page started at %d, want %d", page.Rows[0][0].Int, total+1)
		}
		total, more = total+len(page.Rows), page.HasMore
	}
	return total
}

// DB-11, DB-E06: SET, temp tables and transactions of one session are invisible to
// another.
func TestDBE06LiveSessionIsolation(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			a, b := l.session(), l.session()
			set, get, temp := "SET @fugue_it = 'mine'", "SELECT @fugue_it", "CREATE TEMPORARY TABLE it_temp (a int)"
			if l.pg() {
				set, get = "SET application_name = 'fugue-it-mine'", "SHOW application_name"
			}
			l.run(a, set)
			l.run(a, temp)
			l.run(a, "INSERT INTO it_temp VALUES (1)")
			if got := l.scalar(a, get).Text; got == l.scalar(b, get).Text {
				t.Fatalf("a SET leaked between sessions: %q", got)
			}
			out, err := l.f.svc.RunQuery(t.Context(), &RunInput{SessionID: b, WorkspaceID: testWS, SQL: "SELECT * FROM it_temp"})
			if err != nil || out.Results[0].Err == nil || out.Results[0].Err.Code != errcode.DatabaseQueryFailed {
				t.Fatalf("the temp table is visible in another session: %+v, %v", out.Results, err)
			}
			if l.scalar(a, "SELECT count(*) FROM it_temp").Int != 1 {
				t.Fatal("the owner lost its temp table")
			}
		})
	}
}

// txState reads the transaction state of a session.
func (l *live) txState(sess string) TxInfo {
	l.t.Helper()
	info, err := l.f.svc.TransactionState(l.t.Context(), sess, testWS)
	if err != nil {
		l.t.Fatal(err)
	}
	return info
}

// count is the number of rows of a table, as another session sees it.
func (l *live) count(sess, table string) int64 {
	l.t.Helper()
	return l.scalar(sess, "SELECT count(*) FROM "+table).Int
}

// liveTable creates a table for a test and drops it when the test ends.
func (l *live) liveTable(sess, name string) string {
	l.t.Helper()
	table := name + "_" + string(l.srv.engine)
	l.run(sess, "DROP TABLE IF EXISTS "+table)
	l.run(sess, "CREATE TABLE "+table+" (id int)")
	l.t.Cleanup(func() { l.run(sess, "DROP TABLE IF EXISTS "+table) })
	return table
}

// commitPhase: an uncommitted row is invisible to another session until Commit.
func (l *live) commitPhase(a, b, table string) {
	l.t.Helper()
	l.run(a, "BEGIN")
	l.run(a, "INSERT INTO "+table+" VALUES (1)")
	if !l.txState(a).Open || l.txState(b).Open || l.count(b, table) != 0 {
		l.t.Fatalf("state a=%+v b=%+v, uncommitted rows seen: %d", l.txState(a), l.txState(b), l.count(b, table))
	}
	if info, err := l.f.svc.Commit(l.t.Context(), a, testWS); err != nil || info.Open || l.count(b, table) != 1 {
		l.t.Fatalf("Commit = %+v, %v; rows seen %d", info, err, l.count(b, table))
	}
}

// rollbackPhase: Rollback undoes a delete of the transaction.
func (l *live) rollbackPhase(a, table string) {
	l.t.Helper()
	l.run(a, "START TRANSACTION")
	l.run(a, "DELETE FROM "+table)
	if !l.txState(a).Open {
		l.t.Fatal("START TRANSACTION did not open one")
	}
	if info, err := l.f.svc.Rollback(l.t.Context(), a, testWS); err != nil || info.Open || l.count(a, table) != 1 {
		l.t.Fatalf("Rollback = %+v, %v; rows %d", info, err, l.count(a, table))
	}
}

// DB-E07: a transaction stays open across calls, is invisible to others until
// commit, and Rollback undoes it.
func TestDBE07LiveTransactionAcrossCalls(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			a, b := l.session(), l.session()
			table := l.liveTable(b, "it_tx")
			if l.txState(a).Open {
				t.Fatal("a transaction is open before BEGIN")
			}
			l.commitPhase(a, b, table)
			l.rollbackPhase(a, table)
		})
	}
}

// DB-E07: after a failed statement PostgreSQL's transaction is aborted and
// reported as failed.
func TestDBE07LiveFailedTransactionIsReported(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EnginePostgres {
			continue
		}
		t.Run("pg", func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			sess := l.session()
			l.run(sess, "BEGIN")
			out, err := l.f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess, WorkspaceID: testWS, SQL: "SELECT nope FROM nowhere"})
			if err != nil || out.Results[0].Err == nil || !l.txState(sess).Failed {
				t.Fatalf("failed statement: %+v, %v, state %+v", out.Results, err, l.txState(sess))
			}
			if info, rollbackErr := l.f.svc.Rollback(t.Context(), sess, testWS); rollbackErr != nil || info.Open {
				t.Fatalf("Rollback = %+v, %v", info, rollbackErr)
			}
		})
	}
}

// checkStop starts a 60-second sleep, stops it by cancel or by closing the
// session, and checks that it ended at once.
func (l *live) checkStop(how string) {
	l.t.Helper()
	sess := l.session()
	sleep := "SELECT sleep(60)"
	if l.pg() {
		sleep = "SELECT pg_sleep(60)"
	}
	done := l.f.runAsync(sess, sleep)
	l.waitRunning(sess)
	l.stop(sess, how)
	got := testutil.Await(l.t, done)
	res := got.out.Results[0]
	// PostgreSQL ends the statement with an error; MySQL's SLEEP returns 1 when
	// it is killed.
	stopped := (res.Err != nil && res.Err.Code == errcode.Canceled) || (len(res.Rows) == 1 && res.Rows[0][0].Int == 1)
	if got.err != nil || !stopped {
		l.t.Fatalf("%s: %+v, %v", how, res, got.err)
	}
	if how == "cancel" && l.scalar(sess, sqlSelect1).Int != 1 {
		l.t.Fatal("the session is not usable after a cancel")
	}
}

// DB-E07: cancel, and closing the tab, stop a statement that runs long; the
// session still works after a cancel.
func TestDBE07LiveCancelAndClose(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		for _, how := range []string{"cancel", "close"} {
			t.Run(string(srv.engine)+"/"+how, func(t *testing.T) {
				t.Parallel()
				newLive(t, srv).checkStop(how)
			})
		}
	}
}

// stop cancels the statement of a session or closes the session.
func (l *live) stop(sess, how string) {
	l.t.Helper()
	if how == "close" {
		if err := l.f.svc.CloseSession(l.t.Context(), sess, testWS); err != nil {
			l.t.Fatal(err)
		}
		return
	}
	if cancelled, err := l.f.svc.CancelQuery(l.t.Context(), sess, testWS); err != nil || !cancelled {
		l.t.Fatalf("CancelQuery = %v, %v", cancelled, err)
	}
}

// waitRunning waits until the session shows a statement running.
func (l *live) waitRunning(sess string) {
	l.t.Helper()
	testutil.Poll(l.t, "the statement to run", func() bool {
		info, err := l.f.svc.TransactionState(context.Background(), sess, testWS)
		return err == nil && info.Running
	})
}

// checkMultiple runs three statements in one run and checks the three results.
func (l *live) checkMultiple() {
	l.t.Helper()
	sess := l.session()
	table := l.liveTable(sess, "it_multi")
	out := l.run(sess, "INSERT INTO "+table+" VALUES (1), (2); SELECT id FROM "+table+" ORDER BY id; UPDATE "+table+" SET id = id + 1 WHERE id > 0")
	if len(out.Results) != 3 {
		l.t.Fatalf("%d results", len(out.Results))
	}
	ins, sel, upd := out.Results[0], out.Results[1], out.Results[2]
	if !ins.HasRowsAffected || ins.RowsAffected != 2 || len(ins.Columns) != 0 {
		l.t.Fatalf("insert = %+v", ins)
	}
	if len(sel.Rows) != 2 || sel.Rows[1][0].Int != 2 || sel.Columns[0].Name != "id" {
		l.t.Fatalf("select = %+v", sel)
	}
	if !upd.HasRowsAffected || upd.RowsAffected != 2 || upd.Kind != "write" {
		l.t.Fatalf("update = %+v", upd)
	}
}

// A write, a read and a write in one run: one result each, with rows affected.
func TestDBE06LiveMultipleResults(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			newLive(t, srv).checkMultiple()
		})
	}
}

// checkServerError runs a run whose first statement has a syntax error and checks
// the result: SQLSTATE, position, no password, the run stopped, the session
// usable.
func (l *live) checkServerError() {
	l.t.Helper()
	sess := l.session()
	bad, err := l.f.svc.RunQuery(l.t.Context(), &RunInput{SessionID: sess, WorkspaceID: testWS, SQL: "SELEC 1; SELECT 2"})
	if err != nil || len(bad.Results) != 1 || bad.Results[0].Err == nil {
		l.t.Fatalf("syntax error run = %+v, %v", bad.Results, err)
	}
	e := bad.Results[0].Err
	wantState := map[Engine]string{EnginePostgres: "42601", EngineMySQL: "42000"}[l.srv.engine]
	if e.Code != errcode.DatabaseQueryFailed || e.SQLState != wantState || e.Message == "" || len(e.Message) > MaxServerMessageBytes {
		l.t.Fatalf("error = %+v", e)
	}
	if (l.pg() && e.Position != 1) || strings.Contains(e.Message, itPhrase) {
		l.t.Fatalf("position %d, text %q", e.Position, e.Message)
	}
	if l.scalar(sess, sqlSelect1).Int != 1 {
		l.t.Fatal("the session is not usable after an error")
	}
}

// A statement the server refuses is a result with its SQLSTATE and position.
func TestDBE06LiveServerErrors(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			newLive(t, srv).checkServerError()
		})
	}
}

// Notices of a statement reach the result.
func TestLiveNotices(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			sess := l.session()
			sql := "DROP TABLE IF EXISTS it_no_such_table_zz"
			if l.pg() {
				sql = "DO $$ BEGIN RAISE NOTICE 'hello from the server'; END $$"
			}
			res := l.run(sess, sql).Results[0]
			// MySQL 8 clears the text of a warning before it can be read, so there only
			// the count is reported; PostgreSQL and MariaDB give the text.
			if len(res.Notices) == 0 || (l.pg() && !strings.Contains(res.Notices[0], "hello from the server")) {
				t.Fatalf("notices = %q", res.Notices)
			}
		})
	}
}

// createProcedure creates a stored procedure straight on a connection: the
// classifier splits at the semicolons of a procedure body, so the editor path
// cannot.
func (l *live) createProcedure(statements ...string) {
	l.t.Helper()
	lease, err := l.f.svc.Acquire(l.t.Context(), l.conn.ID, testWS)
	if err != nil {
		l.t.Fatal(err)
	}
	defer lease.Release()
	setup, err := lease.Handle().OpenConn(l.t.Context())
	if err != nil {
		l.t.Fatal(err)
	}
	defer setup.Discard(l.t.Context())
	for _, q := range statements {
		rs, err := setup.Query(l.t.Context(), q)
		if err != nil {
			l.t.Fatal(err)
		}
		rs.Close(l.t.Context())
	}
}

// A multi-result MySQL CALL returns one result per result set.
func TestDBE06LiveMySQLCallReturnsEachResultSet(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EngineMySQL {
			continue
		}
		t.Run("call", func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			sess := l.session()
			l.createProcedure("DROP PROCEDURE IF EXISTS it_two_sets", "CREATE PROCEDURE it_two_sets() BEGIN SELECT 1 AS a; SELECT 'x' AS b, 2 AS c; END")
			out := l.run(sess, "CALL it_two_sets()")
			if len(out.Results) != 2 || out.Results[0].Columns[0].Name != "a" || out.Results[1].Columns[1].Name != "c" || out.Results[1].Rows[0][1].Int != 2 {
				t.Fatalf("results = %+v", out.Results)
			}
			l.run(sess, "DROP PROCEDURE it_two_sets")
		})
	}
}

// DB-E09: export on both engines through real cursors, with the history written.
func TestDBE09LiveExport(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			sess := l.session()
			sql := "SELECT g AS id, concat('=cmd', g) AS note FROM (" + l.series(2500) + ") s ORDER BY g"
			path := filepath.Join(t.TempDir(), "out.csv")
			out, err := l.f.svc.ExportResult(t.Context(), &ExportInput{SessionID: sess, WorkspaceID: testWS, SQL: sql, Format: FormatCSV, Path: path})
			if err != nil || out.Rows != 2500 {
				t.Fatalf("export = %+v, %v", out, err)
			}
			got := readFile(t, path)
			if !strings.HasPrefix(got, "id,note\n1,'=cmd1\n2,'=cmd2\n") || strings.Count(got, "\n") != 2501 {
				t.Fatalf("csv head %q, %d lines", got[:40], strings.Count(got, "\n"))
			}
			if l.scalar(sess, "SELECT 1").Int != 1 {
				t.Fatal("the session is not usable after an export")
			}
		})
	}
}

// Source tables and nullability of PostgreSQL columns are resolved.
func TestLivePostgresColumnSources(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EnginePostgres {
			continue
		}
		t.Run("pg", func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			sess := l.session()
			src := "it_src"
			l.run(sess, "DROP TABLE IF EXISTS "+src)
			l.run(sess, "CREATE TABLE "+src+" (id int NOT NULL, note text)")
			t.Cleanup(func() { l.run(sess, "DROP TABLE IF EXISTS "+src) })
			cols := l.run(sess, "SELECT id, note, 1 AS lit FROM "+src).Results[0].Columns
			if cols[0].SourceTable != "it_src" || cols[0].SourceColumn != "id" || cols[0].SourceSchema != schemaPublic ||
				cols[0].Nullable == nil || *cols[0].Nullable || cols[1].Nullable == nil || !*cols[1].Nullable || cols[2].SourceTable != "" {
				t.Fatalf("columns = %+v", cols)
			}
		})
	}
}
