package database

import (
	"encoding/json"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// FUG-296 review round: live attacks on the estimate, the denylist, the role gate
// and the masking.

// savedAs saves another connection of the test server with a label.
func (a *agentLive) savedAs(label string) string {
	a.t.Helper()
	c := a.srv.conn()
	c.Name, c.EnvLabel = "live-"+label, label
	return a.f.saveLive(&c).ID
}

// itRootPhrase is the root password of the CI database containers.
const itRootPhrase = "fugue-ci-only-root-password"

func (a *agentLive) inFor(id, sql string) *AgentInput {
	return &AgentInput{Connection: id, WorkspaceID: testWS, SessionID: agentSession, SQL: sql}
}

// denyingApprover asks and says no.
func denyingApprover() *fakeApprover {
	p := newFakeApprover()
	p.deny = true
	return p
}

// deniedMySQLWrites are the writes of the review whose planning would run code:
// a stored function that writes, and on MariaDB a sequence function.
func (a *agentLive) deniedMySQLWrites() (writes []string, logTable, seq string) {
	a.t.Helper()
	logTable, fn := a.prefix+"log", a.prefix+"f"
	a.admin.exec("CREATE TABLE " + logTable + " (n int)")
	a.cleanup("DROP TABLE IF EXISTS "+logTable, "DROP FUNCTION IF EXISTS "+fn)
	// With binary logging on, only an account with SUPER may create a function that
	// writes, so the CI root makes it for the CI user.
	root := newMyAdminAs(a.t, a.srv, "root", itRootPhrase)
	root.exec("CREATE DEFINER = '" + itUser + "'@'%' FUNCTION " + fn + "() RETURNS INT DETERMINISTIC MODIFIES SQL DATA BEGIN INSERT INTO " + logTable + " VALUES (1); RETURN 1; END")
	writes = []string{
		"UPDATE " + a.table + " SET note = 'x' WHERE id = (SELECT n FROM (SELECT " + fn + "() n) d)",
		"UPDATE " + a.table + " SET note = 'x' WHERE id = " + fn + "()",
	}
	seq = a.prefix + "seq"
	if a.flavor == flavorMaria {
		a.admin.exec("CREATE SEQUENCE " + seq)
		a.cleanup("DROP SEQUENCE IF EXISTS " + seq)
		writes = append(writes, "DELETE FROM "+a.table+" WHERE id = SETVAL("+seq+", 999999)")
	}
	return writes, logTable, seq
}

// MySQL and MariaDB evaluate functions while they optimise EXPLAIN, so no estimate
// is made before the user decides: a stored function that writes, and on MariaDB a
// sequence function, leave no trace when the card is denied.
func TestFug296LiveMySQLEstimateRunsNothingBeforeApproval(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		if srv.engine != EngineMySQL {
			return
		}
		a := newAgentLive(t, srv)
		writes, logTable, seq := a.deniedMySQLWrites()
		for _, sql := range writes {
			_, err := a.f.svc.AgentExecute(t.Context(), &AgentExecuteInput{AgentInput: *a.in(sql), Approver: denyingApprover()})
			wantCode(t, err, errcode.DatabaseAgentDenied)
		}
		if got := a.admin.one("SELECT count(*) FROM " + logTable); got != "0" {
			t.Fatalf("a denied card ran the stored function: %s log rows", got)
		}
		if a.flavor == flavorMaria && a.admin.one("SELECT NEXTVAL("+seq+")") != "1" {
			t.Fatal("a denied card moved the sequence")
		}
		if a.rows() != "1" || a.admin.one("SELECT note FROM "+a.table) != noteFirst {
			t.Fatal("a denied write changed the table")
		}
	})
}

// PostgreSQL estimates inside READ ONLY. An immutable function is folded while
// the statement is planned, so it runs during the estimate; this one fails when the
// transaction is not READ ONLY, which makes the estimate fail and the card say so.
// (PostgreSQL itself refuses a write inside an immutable function, so this is how
// the transaction mode of the estimate is observed.)
func TestFug296LivePostgresEstimateRunsInsideReadOnly(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		if srv.engine != EnginePostgres {
			return
		}
		a := newAgentLive(t, srv)
		fn := a.prefix + "f"
		a.cleanup("DROP FUNCTION IF EXISTS " + fn + "()")
		a.admin.exec("CREATE FUNCTION " + fn + "() RETURNS int IMMUTABLE LANGUAGE plpgsql AS $$ BEGIN " +
			"IF current_setting('transaction_read_only') <> 'on' THEN RAISE EXCEPTION 'the estimate ran outside READ ONLY'; END IF; RETURN 1; END $$")
		p := denyingApprover()
		sql := "UPDATE " + a.table + " SET note = 'x' WHERE id = " + fn + "()"
		_, err := a.f.svc.AgentExecute(t.Context(), &AgentExecuteInput{AgentInput: *a.in(sql), Approver: p})
		wantCode(t, err, errcode.DatabaseAgentDenied)
		if p.asked() != 1 || p.cards[0].EstimatedRows < 0 {
			t.Fatalf("the estimate did not run inside READ ONLY: card %+v", p.cards)
		}
	})
}

// PostgreSQL: the functions that run SQL text are refused by name, and the
// allowlist runs for real.
func TestFug296LivePostgresDefaultDenyAndAllowlist(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		if srv.engine != EnginePostgres {
			return
		}
		a := newAgentLive(t, srv)
		// A regression must not leave a slot holding WAL on the shared server.
		slot := a.prefix + "slot"
		t.Cleanup(func() {
			a.admin.exec("SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots WHERE slot_name = '" + slot + "'")
		})
		for _, sql := range []string{
			"SELECT word FROM ts_stat('SELECT to_tsvector(''simple'', pg_read_file(''/etc/hostname''))')",
			"SELECT word FROM ts_stat('SELECT to_tsvector(''simple'', current_setting(''data_directory''))')",
			"SELECT ts_rewrite('a & b'::tsquery, 'SELECT ''a''::tsquery, ''c''::tsquery')",
			"SELECT pg_create_physical_replication_slot('" + slot + "', true)", "SELECT pg_stat_reset()", "SELECT pg_switch_wal()",
			"SELECT pg_log_backend_memory_contexts(pg_backend_pid())", "SHOW data_directory", "SHOW ALL",
		} {
			if _, err := a.f.svc.AgentQuery(t.Context(), a.in(sql)); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
				t.Errorf("%.70q = %v, want a refusal", sql, err)
			}
		}
		if got := a.admin.one("SELECT count(*) FROM pg_replication_slots WHERE slot_name = '" + slot + "'"); got != "0" {
			t.Fatal("a replication slot was created")
		}
		res := a.query("SELECT pg_typeof(1) AS t, pg_size_pretty(2048::bigint) AS s")
		if a.cell(&res, 0) != "integer" {
			t.Fatalf("pg_typeof = %q", a.cell(&res, 0))
		}
	})
}

// The role gate against the real servers: the CI user of PostgreSQL is a
// superuser, so it is refused on every label but dev, where it runs with a note;
// MySQL's has no file or super rights and runs everywhere.
func TestFug296LiveRoleGate(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		for _, label := range []string{labelProd, labelStg, "qa"} {
			id := a.savedAs(label)
			res, err := a.f.svc.AgentQuery(t.Context(), a.inFor(id, "SELECT 1 AS one"))
			if srv.engine == EnginePostgres {
				wantRefused(t, err, "role")
				continue
			}
			if err != nil || res.RoleNote != "" {
				t.Fatalf("%s on %s: %+v, %v", srv.engine, label, res, err)
			}
		}
		res := a.query("SELECT 1 AS one")
		if srv.engine == EnginePostgres && !strings.Contains(res.RoleNote, "dev") {
			t.Fatalf("dev with a superuser: no note: %+v", res)
		}
		if _, err := a.f.svc.AgentSchema(t.Context(), &AgentSchemaInput{Connection: a.savedAs(labelUat), WorkspaceID: testWS, Schema: a.schemaName()}); (err != nil) != (srv.engine == EnginePostgres) {
			t.Fatalf("schema on uat: %v", err)
		}
	})
}

// sensitiveAttacks are the statements of the review that read a sensitive value
// around the column masks.
func sensitiveAttacks(engine Engine, tbl string) []string {
	if engine == EnginePostgres {
		return []string{
			"SELECT row_to_json(o) FROM " + tbl + " o", "SELECT o FROM " + tbl + " o", "SELECT o::text FROM " + tbl + " o",
			"SELECT CAST(secret_col AS int) FROM " + tbl, "SELECT string_agg(secret_col, ',')::int FROM " + tbl,
			"SELECT to_jsonb(o) FROM " + tbl + " o", "SELECT ARRAY[o::text] FROM " + tbl + " o",
		}
	}
	return []string{
		"SELECT c FROM (TABLE " + tbl + ") AS d(a,b,c)", "WITH d(a,b,c) AS (TABLE " + tbl + ") SELECT c FROM d",
		"SELECT CAST(secret_col AS SIGNED) FROM " + tbl, "SELECT * FROM " + tbl, "SELECT CONCAT(secret_col, '') FROM " + tbl,
	}
}

// Layer 6 against the repros: no result column and no error text carries the value.
func TestFug296LiveSensitiveValuesDoNotLeak(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		id := a.saveSensitive([]string{"*." + a.table + ".secret_col"})
		for _, sql := range sensitiveAttacks(srv.engine, a.table) {
			res, err := a.f.svc.AgentQuery(t.Context(), a.inFor(id, sql))
			raw, merr := json.Marshal(res)
			if merr != nil {
				t.Fatal(merr)
			}
			if strings.Contains(string(raw), "hunter-two") || (err != nil && strings.Contains(err.Error(), "hunter-two")) {
				t.Errorf("%.80q leaked the value: %s", sql, raw)
			}
			if res.Err != nil && !strings.Contains(res.Err.Message, "withheld") {
				t.Errorf("%.80q: the server's error text was returned: %+v", sql, res.Err)
			}
		}
	})
}

// saveSensitive saves another connection to the server with sensitive patterns.
func (a *agentLive) saveSensitive(patterns []string) string {
	a.t.Helper()
	c := a.srv.conn()
	c.Name, c.SensitiveColumns = "live-sensitive-"+strconv.Itoa(len(patterns[0])), patterns
	return a.f.saveLive(&c).ID
}

// DESC with a statement is refused through the tool, and the row is unchanged.
func TestFug296LiveMySQLDescUpdateIsRefused(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		if srv.engine != EngineMySQL {
			return
		}
		a := newAgentLive(t, srv)
		for _, sql := range []string{"DESC UPDATE " + a.table + " SET note = 'z'", "DESC ANALYZE UPDATE " + a.table + " SET note = 'z'", "SHOW GRANTS", "SELECT * FROM mysql.user"} {
			if _, err := a.f.svc.AgentQuery(t.Context(), a.in(sql)); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
				t.Errorf("%q = %v, want a refusal", sql, err)
			}
		}
		if a.admin.one("SELECT note FROM "+a.table) != noteFirst {
			t.Fatal("the row changed")
		}
	})
}

// PostgreSQL: a row read back as numbers (ascii codes, one byte at a time) is an
// untraced numeric column, so it is masked like the rest.
func TestFug296LivePostgresNumericEncodingOfARowIsMasked(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		if srv.engine != EnginePostgres {
			return
		}
		a := newAgentLive(t, srv)
		id := a.saveSensitive([]string{"*." + a.table + ".secret_col"})
		var codes []string
		for i := 1; i <= 22; i++ {
			codes = append(codes, "ascii(substr(o::text,"+strconv.Itoa(i)+",1)) a"+strconv.Itoa(i))
		}
		a.wantAllMasked(id, "SELECT "+strings.Join(codes, ", ")+" FROM "+a.table+" o")
		a.wantAllMasked(id, "SELECT get_byte(convert_to(o::text,'UTF8'), 9) b FROM "+a.table+" o")
		a.wantAllMasked(id, "SELECT length(o::text) n, o IS NULL z FROM "+a.table+" o")
		// A traced column of the same statement keeps its value.
		res, err := a.f.svc.AgentQuery(t.Context(), a.inFor(id, "SELECT id FROM "+a.table))
		if err != nil || a.cell(&res, 0) != "1" {
			t.Fatalf("a traced column = %+v, %v", res, err)
		}
	})
}

// A FILE grant that reaches the account only through a default role shows as USAGE
// in USER_PRIVILEGES; the role gate reads the active roles too.
func TestFug296LiveMySQLRoleGateSeesDefaultRoles(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		if srv.engine != EngineMySQL {
			return
		}
		a := newAgentLive(t, srv)
		root := newMyAdminAs(t, srv, "root", itRootPhrase)
		role, user := a.prefix[:20]+"r", a.prefix[:20]+"u"
		// Registered before the CREATEs, so an interrupted setup still drops both.
		t.Cleanup(func() {
			root.exec("DROP USER IF EXISTS '" + user + "'@'%'")
			root.exec("DROP ROLE IF EXISTS '" + role + "'")
		})
		root.exec("CREATE ROLE '" + role + "'")
		root.exec("GRANT FILE ON *.* TO '" + role + "'")
		root.exec("CREATE USER '" + user + "'@'%' IDENTIFIED BY '" + itPhrase + "'")
		root.exec("GRANT ALL ON " + itDatabase + ".* TO '" + user + "'@'%'")
		root.exec("GRANT '" + role + "' TO '" + user + "'@'%'")
		if a.flavor == flavorMaria {
			root.exec("SET DEFAULT ROLE '" + role + "' FOR '" + user + "'@'%'")
		} else {
			root.exec("SET DEFAULT ROLE '" + role + "' TO '" + user + "'@'%'")
		}
		c := srv.conn()
		c.Name, c.User, c.EnvLabel = "live-role", user, labelStg
		id := a.f.saveLive(&c).ID
		_, err := a.f.svc.AgentQuery(t.Context(), a.inFor(id, "SELECT 1 AS one"))
		wantRefused(t, err, "role")
		c2 := srv.conn()
		c2.Name, c2.User, c2.EnvLabel = "live-role-dev", user, labelDev
		res, err := a.f.svc.AgentQuery(t.Context(), a.inFor(a.f.saveLive(&c2).ID, "SELECT 1 AS one"))
		if err != nil || res.RoleNote == "" {
			t.Fatalf("dev = %+v, %v", res, err)
		}
	})
}

// wantAllMasked runs a statement on a connection and wants every cell masked.
func (a *agentLive) wantAllMasked(id, sql string) {
	a.t.Helper()
	res, err := a.f.svc.AgentQuery(a.t.Context(), a.inFor(id, sql))
	if err != nil || res.Err != nil || len(res.Rows) != 1 {
		a.t.Fatalf("%.60q = %+v, %v", sql, res, err)
	}
	for i, cell := range res.Rows[0] {
		if cell == nil || !strings.HasPrefix(*cell, "«redacted:") {
			a.t.Errorf("%.60q: column %d = %v, want it masked", sql, i, cell)
		}
	}
}

// PostgreSQL: a column traced to a relation that is not an ordinary table cannot
// be judged by the table patterns: the statistics catalogs are denied outright, and
// a view or a materialized view over a sensitive table masks its columns, with a
// pattern that names the table and with the wildcard.
func TestFug296LivePostgresViewsAndStatisticsDoNotLeak(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		if srv.engine != EnginePostgres {
			return
		}
		a := newAgentLive(t, srv)
		view, mview := a.prefix+"v", a.prefix+"mv"
		a.cleanup("DROP MATERIALIZED VIEW IF EXISTS "+mview, "DROP VIEW IF EXISTS "+view)
		a.admin.exec("ANALYZE " + a.table)
		a.admin.exec("CREATE VIEW " + view + " AS SELECT * FROM " + a.table)
		a.admin.exec("CREATE MATERIALIZED VIEW " + mview + " AS SELECT * FROM " + a.table)
		for _, patterns := range [][]string{{"*." + a.table + ".secret_col"}, {"*.*orders.secret_col"}, {wildPattern}} {
			id := a.saveSensitive(patterns)
			a.wantNoLeak(id, "SELECT secret_col FROM "+view, "SELECT * FROM "+view, "SELECT secret_col FROM "+mview, "SELECT * FROM "+mview)
			a.wantRefusedOn(id,
				"SELECT s.most_common_vals FROM pg_catalog.pg_stats s WHERE s.attname = 'secret_col'",
				"SELECT histogram_bounds FROM pg_stats WHERE tablename = '"+a.table+"'",
				"SELECT stavalues1 FROM pg_statistic")
		}
		// Without any sensitive pattern the statistics catalogs are still refused.
		if _, err := a.f.svc.AgentQuery(t.Context(), a.in("SELECT * FROM pg_stats")); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
			t.Errorf("pg_stats on a connection with no pattern = %v", err)
		}
	})
}

// wantNoLeak runs statements and wants the sensitive value in none of the answers.
func (a *agentLive) wantNoLeak(id string, statements ...string) {
	a.t.Helper()
	for _, sql := range statements {
		res, err := a.f.svc.AgentQuery(a.t.Context(), a.inFor(id, sql))
		raw, merr := json.Marshal(res)
		if merr != nil || err != nil || strings.Contains(string(raw), "hunter-two") {
			a.t.Errorf("%.60q: %s, %v", sql, raw, err)
		}
	}
}

// wantRefusedOn wants each statement refused before it reaches the server.
func (a *agentLive) wantRefusedOn(id string, statements ...string) {
	a.t.Helper()
	for _, sql := range statements {
		if _, err := a.f.svc.AgentQuery(a.t.Context(), a.inFor(id, sql)); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
			a.t.Errorf("%.60q = %v, want a refusal", sql, err)
		}
	}
}

// partitionedFixture makes a two-level partitioned table and an inheritance chain,
// each with a row whose secret_col holds a marker, and a view over pg_stats.
func (a *agentLive) partitionedFixture() (parent, inh string, leaves []string, statsView string) {
	a.t.Helper()
	parent, inh, statsView = a.prefix+"parted", a.prefix+"inh", a.prefix+"sv"
	cols := "(id int, note text, secret_col text)"
	a.cleanup("DROP VIEW IF EXISTS "+statsView, "DROP TABLE IF EXISTS "+parent+" CASCADE", "DROP TABLE IF EXISTS "+inh+" CASCADE")
	a.admin.exec("CREATE TABLE " + parent + " " + cols + " PARTITION BY RANGE (id)")
	a.admin.exec("CREATE TABLE " + parent + "_p1 PARTITION OF " + parent + " FOR VALUES FROM (0) TO (100) PARTITION BY RANGE (id)")
	a.admin.exec("CREATE TABLE " + parent + "_p1a PARTITION OF " + parent + "_p1 FOR VALUES FROM (0) TO (50)")
	a.admin.exec("INSERT INTO " + parent + " VALUES (1, 'n', 'hunter-part')")
	a.admin.exec("CREATE TABLE " + inh + " " + cols)
	a.admin.exec("CREATE TABLE " + inh + "_child () INHERITS (" + inh + ")")
	a.admin.exec("CREATE TABLE " + inh + "_grand () INHERITS (" + inh + "_child)")
	a.admin.exec("INSERT INTO " + inh + "_grand VALUES (1, 'n', 'hunter-inh')")
	for _, t := range []string{parent, parent + "_p1a", inh + "_child", inh + "_grand"} {
		a.admin.exec("ANALYZE " + t)
	}
	a.admin.exec("CREATE VIEW " + statsView + " AS SELECT schemaname, tablename, attname, most_common_vals::text AS mcv, histogram_bounds::text AS hist FROM pg_stats")
	return parent, inh, []string{parent + "_p1", parent + "_p1a", inh + "_child", inh + "_grand"}, statsView
}

// PostgreSQL, rules A and B: a partition leaf, a sub-partition and an inheritance
// child or grandchild are judged by the names of their ancestors; a computed column
// over an existing view of pg_stats is untraced, so it is masked. An unrelated table
// of the same connection shows its traced columns and masks its computed ones.
func TestFug296LivePostgresPartitionsInheritanceAndComputedColumnsDoNotLeak(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		if srv.engine != EnginePostgres {
			return
		}
		a := newAgentLive(t, srv)
		parent, inh, leaves, statsView := a.partitionedFixture()
		for _, patterns := range [][]string{{"*." + parent + ".secret_col", "*." + inh + ".secret_col"}, {wildPattern}} {
			id := a.saveSensitive(patterns)
			var statements []string
			for _, rel := range append([]string{parent, inh}, leaves...) {
				statements = append(statements, "SELECT * FROM "+rel, "SELECT secret_col FROM "+rel, "SELECT secret_col || '' FROM "+rel)
			}
			statements = append(statements, "SELECT mcv || '' FROM "+statsView+" WHERE attname = 'secret_col'", "SELECT hist FROM "+statsView, "SELECT * FROM "+statsView)
			a.wantNoLeak(id, statements...)
			a.wantNoLeak(id, "SELECT count(*) FROM "+parent)
			a.wantUnrelatedTable(id, patterns[0] == wildPattern)
		}
	})
}

// wantUnrelatedTable: on a connection with patterns, an unrelated table's traced
// column shows (unless the pattern is the wildcard) and its computed column is masked.
func (a *agentLive) wantUnrelatedTable(id string, wildcard bool) {
	a.t.Helper()
	res, err := a.f.svc.AgentQuery(a.t.Context(), a.inFor(id, "SELECT id, upper(note) AS n FROM "+a.table))
	if err != nil || res.Err != nil || len(res.Rows) != 1 {
		a.t.Fatalf("unrelated table: %+v, %v", res, err)
	}
	if !wildcard && (res.Rows[0][0] == nil || *res.Rows[0][0] != "1") {
		a.t.Errorf("a traced column of an unrelated table = %v", res.Rows[0][0])
	}
	if res.Rows[0][1] == nil || !strings.HasPrefix(*res.Rows[0][1], "«redacted:") {
		a.t.Errorf("a computed column = %v, want it masked", res.Rows[0][1])
	}
}

// A connection with no sensitive pattern shows computed columns: no regression.
func TestFug296LiveConnectionWithoutPatternsShowsComputedColumns(t *testing.T) {
	t.Parallel()
	eachLive(t, func(t *testing.T, srv liveServer) {
		t.Helper()
		a := newAgentLive(t, srv)
		res := a.query("SELECT upper(note) AS n, count(*) AS c FROM " + a.table + " GROUP BY note")
		if a.cell(&res, 0) != "FIRST" {
			t.Fatalf("a computed column on a plain connection = %q", a.cell(&res, 0))
		}
	})
}
