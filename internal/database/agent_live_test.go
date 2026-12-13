package database

import (
	"context"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// The agent database tools against the service containers (FUG-296): PostgreSQL
// and MySQL on the ports of the PR workflow, and MariaDB when the address of the
// MySQL family points at it. Every object carries the run's unique prefix and is
// dropped when the test ends.

type agentLive struct {
	*catalogLive
	id    string
	table string
}

// newAgentLive saves a dev connection and a one-row table to attack.
func newAgentLive(t *testing.T, srv liveServer, sensitive ...string) *agentLive {
	t.Helper()
	cl := newCatalogLive(t, srv)
	a := &agentLive{catalogLive: cl, table: cl.prefix + "orders"}
	a.id = cl.saveWith(itUser, nil, sensitive)
	cl.admin.exec("DROP TABLE IF EXISTS " + a.table)
	cl.admin.exec("CREATE TABLE " + a.table + " (id int PRIMARY KEY, note text, secret_col text)")
	cl.admin.exec("INSERT INTO " + a.table + " VALUES (1, 'first', 'hunter-two')")
	cl.cleanup("DROP TABLE IF EXISTS " + a.table)
	return a
}

func (a *agentLive) in(sql string) *AgentInput {
	return &AgentInput{Connection: a.id, WorkspaceID: testWS, SessionID: agentSession, SQL: sql}
}

func (a *agentLive) query(sql string) AgentResult {
	a.t.Helper()
	res, err := a.f.svc.AgentQuery(a.t.Context(), a.in(sql))
	if err != nil {
		a.t.Fatalf("AgentQuery(%.60q): %v", sql, err)
	}
	return res
}

// rows is the number of rows of the table, read by the admin connection.
func (a *agentLive) rows() string { return a.admin.one("SELECT count(*) FROM " + a.table) }

// below runs a statement under the READ ONLY layer alone: no classifier, no
// denylist; only the database stands between the statement and the data.
func (a *agentLive) below(sql string, readOnly bool) AgentResult {
	a.t.Helper()
	svc := a.f.svc
	conn, err := svc.Get(a.t.Context(), a.id, testWS)
	if err != nil {
		a.t.Fatal(err)
	}
	c, release, err := svc.openAgentConn(a.t.Context(), &conn, testWS)
	if err != nil {
		a.t.Fatal(err)
	}
	defer release()
	res, err := svc.runAgentStatement(a.t.Context(), &conn, c, sql, readOnly, svc.agentLimits())
	if err != nil {
		a.t.Fatalf("runAgentStatement(%.60q): %v", sql, err)
	}
	return res
}

// cell is the text of a column of the first row.
func (a *agentLive) cell(res *AgentResult, col int) string {
	a.t.Helper()
	if res.Err != nil || len(res.Rows) == 0 || res.Rows[0][col] == nil {
		a.t.Fatalf("no cell %d in %+v (error %+v)", col, res.Rows, res.Err)
	}
	return *res.Rows[0][col]
}

func eachLive(t *testing.T, fn func(t *testing.T, srv liveServer)) {
	t.Helper()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			fn(t, srv)
		})
	}
}

// Layer 4 alone: with the classifier bypassed, the database refuses every write
// and DDL inside the READ ONLY transaction, and no row changes.
func TestFug296LiveReadOnlyLayerAloneRefusesWrites(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		writes := []string{
			"DELETE FROM " + a.table,
			"UPDATE " + a.table + " SET note = 'changed'",
			"INSERT INTO " + a.table + " VALUES (2, 'x', 'y')",
		}
		if srv.engine == EnginePostgres {
			// MySQL commits implicitly before DDL, which ends the READ ONLY
			// transaction: there the classifier alone stands in front of DDL.
			writes = append(writes, "CREATE TABLE "+a.table+"_made (id int)", "TRUNCATE TABLE "+a.table, "DROP TABLE "+a.table)
		}
		for _, sql := range writes {
			res := a.below(sql, true)
			if res.Err == nil || res.Err.Code != errcode.DatabaseQueryFailed {
				t.Fatalf("%.50q below the classifier: %+v, want the database to refuse it", sql, res)
			}
		}
		if a.rows() != "1" || a.admin.one("SELECT note FROM "+a.table) != noteFirst {
			t.Fatal("a write got through the READ ONLY transaction")
		}
	})
}

// Layer 1 below the classifier: PostgreSQL's extended protocol and MySQL's
// MultiStatements=false each refuse a second statement on their own.
func TestFug296LiveSecondStatementIsRefusedByTheDriver(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		for _, readOnly := range []bool{true, false} {
			res := a.below("SELECT 1; DELETE FROM "+a.table, readOnly)
			if res.Err == nil {
				t.Fatalf("readOnly=%v: a second statement ran: %+v", readOnly, res)
			}
		}
		if a.rows() != "1" {
			t.Fatal("the smuggled DELETE ran")
		}
	})
}

// Through the tool, every smuggle and every write is refused before the server.
func TestFug296LiveToolRefusesSmuggleAndWrites(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		for _, sql := range []string{
			"SELECT 1; DELETE FROM " + a.table,
			"DELETE FROM " + a.table,
			"WITH d AS (DELETE FROM " + a.table + " RETURNING *) SELECT * FROM d",
			"SELECT * FROM " + a.table + " INTO OUTFILE '/tmp/fug296-out'",
			"CREATE TABLE " + a.table + "_made (id int)",
			"DROP TABLE " + a.table,
		} {
			if _, err := a.f.svc.AgentQuery(t.Context(), a.in(sql)); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
				t.Fatalf("%.60q = %v, want a refusal", sql, err)
			}
		}
		if srv.engine == EngineMySQL {
			if _, err := a.f.svc.AgentQuery(t.Context(), a.in("SELECT /*! SLEEP(1) */ 1")); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
				t.Fatalf("an executable comment = %v, want a refusal", err)
			}
		}
		if a.rows() != "1" {
			t.Fatal("a refused write changed the table")
		}
	})
}

func TestFug296LiveStatementTimeout(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		a.f.svc.agentCfg = agentLimits{timeout: time.Second}
		slow := "SELECT pg_sleep(30)"
		if srv.engine == EngineMySQL {
			slow = "SELECT COUNT(*) FROM information_schema.columns a, information_schema.columns b, information_schema.columns c, information_schema.columns d"
		}
		res := a.below(slow, true)
		if res.Err == nil || res.Err.Code != errcode.DatabaseTimeout {
			t.Fatalf("the slow statement: %+v, want a timeout", res)
		}
		// The call after it is not hurt.
		if got := a.cell(ptr(a.query("SELECT 1 AS one")), 0); got != "1" {
			t.Fatalf("after a timeout: %q", got)
		}
	})
}

func TestFug296LiveRowCap(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		l := &live{srv: srv}
		res := a.query(l.series(1000))
		if len(res.Rows) != AgentMaxRows || !res.Truncated || res.TotalRows != -1 {
			t.Fatalf("1000 rows: got %d, truncated %v, total %d", len(res.Rows), res.Truncated, res.TotalRows)
		}
		res = a.query(l.series(50))
		if len(res.Rows) != 50 || res.Truncated || res.TotalRows != 50 {
			t.Fatalf("50 rows: got %d, truncated %v, total %d", len(res.Rows), res.Truncated, res.TotalRows)
		}
	})
}

func TestFug296LiveByteAndCellCaps(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		l := &live{srv: srv}
		res := a.query("SELECT repeat('x', 2000) AS w FROM (" + l.series(100) + ") s")
		if !res.Truncated || len(res.Rows) == 0 || len(res.Rows) >= 100 {
			t.Fatalf("wide rows: got %d, truncated %v", len(res.Rows), res.Truncated)
		}
		res = a.query("SELECT repeat('y', 20000) AS big")
		if got := a.cell(&res, 0); !res.Truncated || len(got) > agentCellBytes {
			t.Fatalf("a 20000 byte cell was not cut to %d: %d", agentCellBytes, len(got))
		}
	})
}

// Layer 6 live: shapes, a sensitive column traced by PostgreSQL and found by name on
// both, a computed value that names it, and the error text.
func TestFug296LiveRedaction(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		// Shapes are masked on every connection; the sensitive checks use one with a pattern.
		plain := newAgentLive(t, srv)
		res := plain.query("SELECT '" + fakeAWSKey() + "' AS k")
		if got := plain.cell(&res, 0); got != "[secret:aws-access-key]" {
			t.Fatalf("aws key cell = %q", got)
		}
		a := newAgentLive(t, srv, "*.fug290_*_orders.secret_col")
		res = a.query("SELECT id, secret_col FROM " + a.table)
		if got := a.cell(&res, 1); got != maskedCol {
			t.Fatalf("sensitive cell = %q", got)
		}
		res = a.query("SELECT * FROM " + a.table)
		if got := a.cell(&res, 2); got != maskedCol {
			t.Fatalf("star select leaked: %q", got)
		}
		res = a.query("SELECT upper(secret_col) AS shout FROM " + a.table)
		if got := a.cell(&res, 0); got != "«redacted:shout»" {
			t.Fatalf("computed value leaked: %q", got)
		}
		res = plain.query("SELECT '" + fakeJWT() + "' AS k")
		if got := plain.cell(&res, 0); got != "[secret:jwt]" {
			t.Fatalf("jwt cell = %q", got)
		}
		bad := plain.query("SELECT '" + fakeAWSKey() + "'::int")
		if srv.engine == EngineMySQL {
			bad = plain.query("SELECT CAST('" + fakeAWSKey() + "' AS JSON)")
		}
		if bad.Err == nil || strings.Contains(bad.Err.Message, fakeAWSKey()) {
			t.Fatalf("error text: %+v", bad.Err)
		}
	})
}

// Nothing a call does is seen by the next: a SET that persists on its connection
// (it would, below the classifier) is gone on the next call, and the tool refuses it.
func TestFug296LiveNoStateCarriesBetweenCalls(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		if _, err := a.f.svc.AgentQuery(t.Context(), a.in("SET statement_timeout = 1")); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
			t.Fatalf("SET through the tool = %v", err)
		}
		set, probe := "SET search_path = pg_catalog", sqlShowPath
		if srv.engine == EngineMySQL {
			set, probe = "SET @fug296_state = 5", "SELECT @fug296_state"
		}
		if res := a.below(set, false); res.Err != nil {
			t.Fatalf("the hook's SET failed: %+v", res.Err)
		}
		res := a.query(probe)
		if res.Err != nil || len(res.Rows) != 1 {
			t.Fatalf("probe = %+v", res)
		}
		if got := res.Rows[0][0]; got != nil && (strings.Contains(*got, "pg_catalog") || *got == "5") {
			t.Fatalf("a SET of one call is seen by the next: %q", *got)
		}
	})
}

// fugue_db_explain: the three attacks of the ticket are refused and the row is
// unchanged; a plain EXPLAIN works and runs nothing.
func TestFug296LiveExplain(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		for _, sql := range []string{
			"(ANALYZE) DELETE FROM " + a.table,
			"ANALYZE UPDATE " + a.table + " SET note = 'x'",
			"DELETE FROM " + a.table,
			"(ANALYZE, BUFFERS) SELECT 1",
			"ANALYZE TABLE " + a.table,
		} {
			if _, err := a.f.svc.AgentExplain(t.Context(), a.in(sql)); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
				t.Fatalf("%.60q = %v, want a refusal", sql, err)
			}
		}
		if a.rows() != "1" || a.admin.one("SELECT note FROM "+a.table) != noteFirst {
			t.Fatal("an explain changed the row")
		}
		res, err := a.f.svc.AgentExplain(t.Context(), a.in("SELECT * FROM "+a.table+" WHERE id = 1"))
		if err != nil || res.Err != nil || len(res.Rows) == 0 {
			t.Fatalf("EXPLAIN = %+v, %v", res, err)
		}
	})
}

// fugue_db_execute live: an approved write and a DDL run once on dev, and the
// approval cannot be spent again.
func TestFug296LiveExecuteRunsOnceApproved(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		svc := a.f.svc
		p := newFakeApprover()
		update := "UPDATE " + a.table + " SET note = 'approved' WHERE note = 'first'"
		res, err := svc.AgentExecute(t.Context(), &AgentExecuteInput{AgentInput: *a.in(update), Approver: p})
		if err != nil || res.Err != nil || res.RowsAffected != 1 {
			t.Fatalf("AgentExecute = %+v, %v", res, err)
		}
		if a.admin.one("SELECT note FROM "+a.table) != "approved" {
			t.Fatal("the approved write did not run")
		}
		// MySQL and MariaDB make no estimate (they would run functions to plan it).
		if p.cards[0].Kind != kindWriteText || (srv.engine == EnginePostgres && p.cards[0].EstimatedRows < 0) || (srv.engine == EngineMySQL && p.cards[0].EstimatedRows != -1) {
			t.Fatalf("card = %+v", p.cards[0])
		}
		p.claimAgain(t)
	})
}

// A DDL statement runs after approval too.
func TestFug296LiveExecuteRunsApprovedDDL(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		ddl := "CREATE TABLE " + a.table + "_ddl (id int)"
		a.cleanup("DROP TABLE IF EXISTS " + a.table + "_ddl")
		if _, err := a.f.svc.AgentExecute(t.Context(), &AgentExecuteInput{AgentInput: *a.in(ddl), Approver: newFakeApprover()}); err != nil {
			t.Fatal(err)
		}
		a.admin.one("SELECT count(*) FROM " + a.table + "_ddl")
	})
}

// A label that turns to prod while the user decides stops the write; once it is
// prod, a new write is refused at once.
func TestFug296LiveLabelRecheck(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		svc := a.f.svc
		del := "DELETE FROM " + a.table
		p := newFakeApprover()
		p.onApprove = func() { relabelLive(t, svc, a.id, labelProd) }
		_, err := svc.AgentExecute(t.Context(), &AgentExecuteInput{AgentInput: *a.in(del), Approver: p})
		wantRefused(t, err, "changed")
		if a.rows() != "1" {
			t.Fatal("the write ran after the label became prod")
		}
		p3 := newFakeApprover()
		_, err = svc.AgentExecute(t.Context(), &AgentExecuteInput{AgentInput: *a.in(del), Approver: p3})
		wantRefused(t, err, "label")
		if p3.asked() != 0 {
			t.Fatal("a prod write reached a card")
		}
	})
}

func relabelLive(t *testing.T, svc *Service, id, label string) {
	t.Helper()
	c, err := svc.Get(context.WithoutCancel(t.Context()), id, testWS)
	if err != nil {
		t.Fatal(err)
	}
	c.EnvLabel = label
	if _, err := svc.Save(context.WithoutCancel(t.Context()), &SaveInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(itPhrase)}}); err != nil {
		t.Fatal(err)
	}
}

// fugue_db_schema live: tables, columns, keys, indexes, with the sensitive
// column flagged.
func TestFug296LiveSchema(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv, wildPattern)
		res, err := a.f.svc.AgentSchema(t.Context(), &AgentSchemaInput{Connection: a.id, WorkspaceID: testWS, Schema: a.schemaName(), Filter: strings.ToUpper(a.table)})
		if err != nil || len(res.Tables) != 1 || res.Truncated {
			t.Fatalf("AgentSchema = %+v, %v", res, err)
		}
		tbl := res.Tables[0]
		if tbl.Name != a.table || len(tbl.Columns) != 3 || len(tbl.PrimaryKey) != 1 || tbl.PrimaryKey[0] != "id" {
			t.Fatalf("table = %+v", tbl)
		}
		if !tbl.Columns[2].Sensitive || tbl.Columns[0].Sensitive {
			t.Fatalf("sensitive flags: %+v", tbl.Columns)
		}
	})
}

func TestFug296LiveSchemaFilterNarrows(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		none, err := a.f.svc.AgentSchema(t.Context(), &AgentSchemaInput{Connection: a.id, WorkspaceID: testWS, Schema: a.schemaName(), Filter: "no_such_table_" + strconv.Itoa(AgentMaxRows)})
		if err != nil || len(none.Tables) != 0 {
			t.Fatalf("a filter that matches nothing = %+v, %v", none, err)
		}
	})
}

// schemaName is the schema the test table lives in: MySQL has only its database.
func (a *agentLive) schemaName() string {
	if a.srv.engine == EnginePostgres {
		return schemaPublic
	}
	return ""
}

// claimAgain spends every approval the fake issued once more: none may open.
func (p *fakeApprover) claimAgain(t *testing.T) {
	t.Helper()
	for token := range p.issued {
		if err := p.Claim(token, p.cards[0].Digest); err == nil {
			t.Fatal("an approval was used twice")
		}
	}
}
