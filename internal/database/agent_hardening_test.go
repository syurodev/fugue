package database

import (
	"context"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

func wantAllRefused(t *testing.T, engine Engine, check func(string, Engine) (classify.Statement, error), statements ...string) {
	t.Helper()
	for _, sql := range statements {
		if _, err := check(sql, engine); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
			t.Errorf("%q = %v, want a refusal", sql, err)
		}
	}
}

// On PostgreSQL every function named pg_* is denied unless it is on the reviewed
// list, in any case, quoted, schema-qualified or spelled with U&"".
func TestFug296PostgresDeniesEveryUnlistedPgFunction(t *testing.T) {
	t.Parallel()
	for _, name := range []string{
		"pg_create_physical_replication_slot", "pg_drop_replication_slot", "pg_stat_reset", "pg_switch_wal", "pg_backup_start",
		"pg_log_backend_memory_contexts", "pg_reload_conf", "pg_stat_reset_shared", "pg_current_wal_lsn", "pg_get_keywords",
		"pg_import_system_collations", "pg_promote", "pg_wal_replay_pause", "pg_made_up_function",
	} {
		for _, sql := range pgVariants(name) {
			wantAllRefused(t, EnginePostgres, checkRead, sql)
			wantAllRefused(t, EnginePostgres, checkExplain, sql)
			wantAllRefused(t, EnginePostgres, checkWrite, "INSERT INTO t "+sql)
		}
	}
}

// The core functions that run the SQL text they are given are denied by name,
// so a denied function inside the text never runs.
func TestFug296PostgresDeniesFunctionsThatRunSQLText(t *testing.T) {
	t.Parallel()
	wantAllRefused(t, EnginePostgres, checkRead,
		"SELECT word FROM ts_stat('SELECT to_tsvector(''simple'', pg_read_file(''/etc/hostname''))')",
		`SELECT word FROM "TS_STAT"('SELECT 1')`,
		"SELECT ts_rewrite('a & b'::tsquery, 'SELECT t, s FROM aliases')",
		"SELECT pg_catalog.ts_rewrite('a'::tsquery, 'SELECT 1, 2')",
		"SELECT * FROM crosstab('SELECT 1,2,3') AS ct(a int, b int)",
		"SELECT * FROM crosstab2('SELECT 1,2,3') AS ct(a int, b int)",
		"SELECT * FROM connectby('t', 'a', 'b', 'x', 1) AS c(a text)",
		"SELECT * FROM xpath_table('a', 'b', 't', '/x', 'true') AS x(a text)",
		"SELECT cursor_to_xml('c'::refcursor, 1, false, false, '')",
		"SELECT table_to_xml('t', false, false, '')",
		"SELECT query_to_xml_and_xmlschema('SELECT 1', false, false, '')",
		"SELECT schema_to_xml('public', false, false, '')",
		"SELECT database_to_xml(false, false, '')",
		"SELECT * FROM dblink('x', 'SELECT 1') AS d(a int)",
		"SELECT lo_get(1)",
	)
}

// The allowlist works, and catalogs that merely start with pg_ stay readable.
func TestFug296PostgresAllowlistedFunctionsAndCatalogsRun(t *testing.T) {
	t.Parallel()
	for _, sql := range []string{
		"SELECT pg_typeof(1)", "SELECT PG_TYPEOF(1)", `SELECT "pg_typeof"(1)`, "SELECT pg_catalog.pg_typeof(1)", `SELECT "pg_catalog"."pg_size_pretty"(1024)`,
		"SELECT pg_size_pretty(pg_total_relation_size('t'))", "SELECT pg_column_size(1)", "SELECT pg_relation_size('t'), pg_table_size('t'), pg_indexes_size('t')",
		"SELECT pg_get_viewdef('v'::regclass)", "SELECT pg_get_indexdef(1)", "SELECT pg_get_constraintdef(1)", "SELECT pg_get_functiondef(1)",
		"SELECT pg_get_triggerdef(1)", "SELECT pg_get_expr(adbin, adrelid) FROM pg_attrdef", "SELECT pg_get_userbyid(10)",
		"SELECT pg_get_serial_sequence('t', 'id')", "SELECT pg_encoding_to_char(6)", "SELECT pg_is_in_recovery()", "SELECT pg_postmaster_start_time()",
		"SELECT pg_backend_pid()", "SELECT pg_has_role('x', 'MEMBER')", "SELECT pg_table_is_visible(1)",
		"SELECT * FROM pg_tables", "SELECT * FROM pg_catalog.pg_class", "SELECT * FROM pg_stat_activity", "SELECT * FROM pg_indexes",
		sqlShowPath, "SHOW statement_timeout",
	} {
		if _, err := checkRead(sql, EnginePostgres); err != nil {
			t.Errorf("%q: %v", sql, err)
		}
	}
}

func TestFug296PostgresDeniesShowOfServerFilesAndAll(t *testing.T) {
	t.Parallel()
	wantAllRefused(t, EnginePostgres, checkRead,
		"SHOW ALL", "show all", "SHOW data_directory", "SHOW config_file", "SHOW hba_file", "SHOW ident_file", "SHOW log_directory",
		"SHOW ssl_cert_file", "SHOW ssl_key_file", "SHOW unix_socket_file", `SHOW "data_directory"`, "SHOW external_pid_file",
	)
}

func TestFug296PostgresDeniesCredentialCatalogs(t *testing.T) {
	t.Parallel()
	wantAllRefused(t, EnginePostgres, checkRead,
		"SELECT * FROM pg_authid", "SELECT * FROM pg_shadow", "SELECT s.most_common_vals FROM pg_catalog.pg_stats s", "SELECT * FROM pg_stats_ext", "SELECT * FROM pg_stats_ext_exprs", "SELECT * FROM pg_statistic", "SELECT * FROM pg_statistic_ext", "SELECT * FROM pg_statistic_ext_data", "SELECT * FROM pg_settings", "SELECT * FROM pg_catalog.pg_file_settings", "SELECT * FROM pg_hba_file_rules", "SELECT * FROM pg_ident_file_mappings", "SELECT * FROM pg_user_mapping", "SELECT * FROM pg_user_mappings",
		"TABLE pg_catalog.pg_authid", `SELECT * FROM "PG_USER_MAPPING"`, "SELECT subconninfo FROM pg_subscription",
	)
}

// MySQL: DESC and DESCRIBE with a statement, ANALYZE or FORMAT run or plan it, so
// they are never a plain read; DESC <table> still is.
func TestFug296MySQLDescWithAStatementIsNotARead(t *testing.T) {
	t.Parallel()
	wantAllRefused(t, EngineMySQL, checkRead,
		"DESC UPDATE t SET a = 1", "DESCRIBE UPDATE t SET a = 1", "DESC DELETE FROM t", "DESC ANALYZE UPDATE t SET a = 1",
		"DESC ANALYZE SELECT 1", "DESC FORMAT=JSON DELETE FROM t", "DESC FORMAT=JSON SELECT 1", "desc analyze update t set a = 1",
		"DESC INSERT INTO t VALUES (1)", "DESCRIBE SELECT 1", "DESC REPLACE INTO t VALUES (1)",
	)
	for _, sql := range []string{"DESC t", "DESCRIBE orders", "DESC orders id", "DESC `update`"} {
		if _, err := checkRead(sql, EngineMySQL); err != nil {
			t.Errorf("%q: %v", sql, err)
		}
	}
	if k := classify.Classify("DESC UPDATE t SET a = 1", classify.MySQL); k != classify.Write {
		t.Errorf("DESC UPDATE = %s, want write", k)
	}
}

func TestFug296MySQLDeniesCredentialTablesAndWaits(t *testing.T) {
	t.Parallel()
	wantAllRefused(t, EngineMySQL, checkRead,
		"SELECT * FROM mysql.user", "SELECT authentication_string FROM MYSQL.USER", "SELECT * FROM `mysql`.`user`", "SELECT * FROM mysql . user",
		"SELECT * FROM mysql.global_priv", "SELECT * FROM information_schema.COLUMN_STATISTICS", "SELECT histogram FROM information_schema.column_statistics", "SELECT * FROM mysql.column_stats", "SELECT * FROM mysql.table_stats", "SELECT * FROM mysql.index_stats", "SELECT * FROM mysql.slave_master_info", "SELECT * FROM mysql.replica_master_info", "SELECT * FROM mysql.slave_relay_log_info", "SELECT * FROM mysql.servers", "SELECT * FROM slave_master_info", "SELECT * FROM mysql.password_history", "SELECT * FROM global_priv",
		"SHOW GRANTS", "SHOW GRANTS FOR 'a'@'b'", "show create user root", "SHOW CREATE USER CURRENT_USER",
		"SELECT MASTER_GTID_WAIT('x')", "SELECT master_pos_wait('f', 1)", "SELECT SOURCE_POS_WAIT('f', 1)",
		"SELECT WAIT_FOR_EXECUTED_GTID_SET('x')", "SELECT SERVICE_GET_READ_LOCKS('n', 1)", "SELECT service_get_write_locks('n', 1)",
	)
	for _, sql := range []string{sqlShowTables, "SHOW INDEX FROM t", "SELECT * FROM mydb.user", "SELECT 'mysql.user'"} {
		if _, err := checkRead(sql, EngineMySQL); err != nil {
			t.Errorf("%q: %v", sql, err)
		}
	}
}

// Stored credential hashes are masked wherever they appear in a cell.
func TestFug296CredentialHashesAreMasked(t *testing.T) {
	t.Parallel()
	s := &Service{}
	hash := "*" + strings.Repeat("A1", 20)
	for name, in := range map[string]string{
		"mysql hash":        "root:" + hash,
		"identified by":     "CREATE USER 'a'@'b' IDENTIFIED BY PASSWORD '" + hash + "'",
		"identified with":   "CREATE USER 'a' IDENTIFIED WITH mysql_native_password AS 'x'",
		"postgres md5":      "md5" + strings.Repeat("0f", 16),
		"postgres scram":    "SCRAM-SHA-256$4096:c2FsdA==$c3RvcmVk:c2VydmVy",
		"caching sha2":      "$A$005$abcdefghijklmnopqrstuvwxyz0123456789",
		"lower case hash":   strings.ToLower(hash),
		"hash inside a row": "a|" + hash + "|b",
	} {
		got := s.maskText(in)
		if strings.Contains(got, strings.Repeat("A1", 20)) || strings.Contains(strings.ToLower(got), strings.Repeat("a1", 20)) ||
			strings.Contains(got, "c3RvcmVk") || strings.Contains(got, "abcdefghijklmnop") || strings.Contains(got, strings.Repeat("0f", 16)) || strings.Contains(got, "'x'") {
			t.Errorf("%s: %q survived as %q", name, in, got)
		}
	}
	if got := s.maskText("a plain value"); got != "a plain value" {
		t.Errorf("a plain value became %q", got)
	}
}

// A connection with sensitive columns never quotes the server's error text, which
// repeats the value it could not read.
func TestFug296SensitiveConnectionsWithholdServerErrorText(t *testing.T) {
	t.Parallel()
	a := newSensitiveFixture(t)
	res, err := a.query("SELECT err")
	if err != nil || res.Err == nil || res.Err.SQLState != "22P02" || strings.Contains(res.Err.Message, "bad input") || res.Err.Message == "" {
		t.Fatalf("error = %+v, %v", res.Err, err)
	}
	plain := newAgentFixture(t)
	plain.driver.script = func(c *fakeConn) {
		c.script("SELECT err", &fakeScript{err: newQueryError(errcode.DatabaseQueryFailed, "22P02", "bad input here", 0, &Spec{})})
	}
	res, err = plain.query("SELECT err")
	if err != nil || res.Err == nil || !strings.Contains(res.Err.Message, "bad input here") {
		t.Fatalf("a connection with no sensitive column lost its error text: %+v, %v", res.Err, err)
	}
}

func (a *agentFixture) scriptRows(sql string, cols []ResultColumn, row ...Value) {
	prev := a.driver.script
	a.driver.script = func(c *fakeConn) {
		if prev != nil {
			prev(c)
		}
		c.script(sql, &fakeScript{cols: cols, rows: [][]Value{row}})
	}
}

// PostgreSQL: a whole row, its json or its text form, and a cast, are untraced
// columns that carry the sensitive value; they are masked when the statement
// names a table that has a sensitive column. A plain count is not.
func TestFug296PostgresMasksRowsJSONAndTextOfASensitiveTable(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	c := a.conn
	c.SensitiveColumns = []string{"*.users.secret_col"}
	a.conn = a.saveWithPassword(&c)
	secret := text(`{"id":1,"secret_col":"hunter-two"}`)
	for sql, typeName := range map[string]string{
		"SELECT row_to_json(o) FROM users o": colTypeJSON, "SELECT to_jsonb(o) FROM users o": "jsonb", "SELECT o FROM users o": "oid:16385",
		"SELECT o::text FROM users o": typeText, "SELECT ARRAY[o::text] FROM users o": "_text", "SELECT to_json(o)::bytea FROM users o": "bytea",
	} {
		a.scriptRows(sql, []ResultColumn{{Name: "x", TypeName: typeName}}, secret)
		if got := a.firstCell(sql); got != "«redacted:x»" {
			t.Errorf("%q (%s) = %q", sql, typeName, got)
		}
	}
	a.scriptRows("SELECT count(*) FROM users", []ResultColumn{{Name: "count", TypeName: "int8"}}, Value{Kind: KindInt, Int: 3})
	// Every untraced column is masked, numbers included: a row can be read back as
	// ascii codes. (A traced column of a table with no sensitive pattern keeps its
	// value; see the live test.)
	if got := a.firstCell("SELECT count(*) FROM users"); got != "«redacted:count»" {
		t.Errorf("a count over the table = %q", got)
	}
	// A connection with sensitive patterns masks every untraced column, named table
	// or not (a view of pg_stats, a computed value over anything).
	a.scriptRows("SELECT now()", []ResultColumn{{Name: "now", TypeName: typeText}}, text(dateText))
	if got := a.firstCell("SELECT now()"); got != "«redacted:now»" {
		t.Errorf("an untraced column on a connection with sensitive patterns = %q", got)
	}
}

// A connection with no sensitive pattern masks no column: computed values and
// aggregates show, so normal connections do not change.
func TestFug296ConnectionWithoutPatternsShowsComputedColumns(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.scriptRows("SELECT now()", []ResultColumn{{Name: "now", TypeName: typeText}}, text(dateText))
	a.scriptRows("SELECT count(*) FROM users", []ResultColumn{{Name: "count", TypeName: "int8"}}, Value{Kind: KindInt, Int: 3})
	if a.firstCell("SELECT now()") != dateText || a.firstCell("SELECT count(*) FROM users") != "3" {
		t.Fatal("a connection with no sensitive pattern masked a computed column")
	}
}

// Rule B: a traced column is shown only when neither its table nor any ancestor of
// it, by partition or inheritance, matches a pattern.
func TestFug296TracedColumnsAreMaskedByTheirAncestorsToo(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	c := a.conn
	c.SensitiveColumns = []string{"*.orders.secret_col"}
	a.conn = a.saveWithPassword(&c)
	leaf := func(anc ...SourceTable) []ResultColumn {
		return []ResultColumn{{Name: colSecret, SourceSchema: schemaPublic, SourceTable: "orders_p1", SourceColumn: colSecret, SourceRelKind: "r", SourceAncestors: anc}}
	}
	for name, cols := range map[string][]ResultColumn{
		"partition leaf":    leaf(SourceTable{Schema: schemaPublic, Table: ordersTable}),
		"sub-partition":     leaf(SourceTable{Schema: schemaPublic, Table: "orders_p"}, SourceTable{Schema: schemaPublic, Table: ordersTable}),
		"inheritance child": leaf(SourceTable{Schema: schemaPublic, Table: ordersTable}),
	} {
		sql := "SELECT * FROM " + strings.ReplaceAll(name, " ", "_")
		a.scriptRows(sql, cols, text("hunter-part"))
		if got := a.firstCell(sql); got != maskedCol {
			t.Errorf("%s = %q", name, got)
		}
	}
	a.scriptRows("SELECT * FROM unrelated", leaf(SourceTable{Schema: schemaPublic, Table: "other_parent"}), text("visible"))
	if got := a.firstCell("SELECT * FROM unrelated"); got != visibleCell {
		t.Errorf("a leaf of an unrelated parent = %q", got)
	}
}

// MySQL traces no column, so any statement that names a table with a sensitive
// column masks every result column: a column list on TABLE t and on a CTE of it
// cannot be told from another column.
func TestFug296MySQLMasksEveryColumnOnAConnectionWithSensitivePatterns(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("my-db")
	c.Engine, c.Port, c.SSL = EngineMySQL, 3306, SSL{Mode: SSLRequire}
	c.SensitiveColumns = []string{"*.users.secret_col"}
	saved := f.saveWithPassword(&c)
	cols := []ResultColumn{{Name: "c", TypeName: typeText}}
	scripts := []string{
		"SELECT c FROM (TABLE users) AS d(a,b,c)", "WITH d(a,b,c) AS (TABLE users) SELECT c FROM d", "SELECT * FROM users", "SELECT 1 FROM users",
	}
	f.driver.script = func(fc *fakeConn) {
		for _, sql := range scripts {
			fc.script(sql, &fakeScript{cols: cols, rows: [][]Value{{text("hunter-two")}}})
		}
		fc.script(selectOne, &fakeScript{cols: cols, rows: [][]Value{{text(visibleCell)}}})
	}
	for _, sql := range scripts {
		res, err := f.svc.AgentQuery(t.Context(), &AgentInput{Connection: saved.ID, WorkspaceID: testWS, SessionID: agentSession, SQL: sql})
		if err != nil || res.Err != nil || res.Rows[0][0] == nil || *res.Rows[0][0] != maskedC {
			t.Errorf("%q = %+v, %v", sql, res, err)
		}
	}
	res, err := f.svc.AgentQuery(t.Context(), &AgentInput{Connection: saved.ID, WorkspaceID: testWS, SessionID: agentSession, SQL: selectOne})
	if err != nil || res.Err != nil || *res.Rows[0][0] != maskedC {
		t.Errorf("MySQL traces nothing, so a statement that names no table is masked too = %+v, %v", res, err)
	}
}

// The role check (layer 4b), PostgreSQL: a powerful role is refused on every label
// but dev, where it runs with a note.
func TestFug296PostgresRoleGate(t *testing.T) {
	t.Parallel()
	for label, refused := range map[string]bool{labelDev: false, labelStg: true, labelUat: true, labelProd: true, "qa": true} {
		t.Run(label, func(t *testing.T) {
			t.Parallel()
			a := newAgentFixture(t)
			a.relabel(label)
			a.driver.script = func(c *fakeConn) {
				c.script(pgRolePrivilegeSQL, &fakeScript{cols: []ResultColumn{{Name: "p"}}, rows: [][]Value{{{Kind: KindBool, Bool: true}}}})
			}
			res, err := a.query(selectOne)
			if refused {
				wantRefused(t, err, "role")
				if a.reached(selectOne) {
					t.Fatal("the statement reached a powerful role")
				}
				return
			}
			if err != nil || res.RoleNote == "" {
				t.Fatalf("dev = %+v, %v", res, err)
			}
		})
	}
	plain := newAgentFixture(t)
	plain.relabel(labelProd)
	res, err := plain.query(selectOne)
	if err != nil || res.RoleNote != "" {
		t.Fatalf("a plain role on prod = %+v, %v", res, err)
	}
}

// The role check, MySQL and MariaDB: SUPER, FILE or SYSTEM_VARIABLES_ADMIN.
func TestFug296MySQLRoleGate(t *testing.T) {
	t.Parallel()
	for privs, refused := range map[string]bool{
		"SELECT,INSERT": false, "SELECT,SUPER": true, "FILE": true, "select,system_variables_admin": true, "SELECT, FILE ,UPDATE": true, "": false,
	} {
		f := newFixture(t)
		c := pgConn("my-gate")
		c.Engine, c.Port, c.SSL, c.EnvLabel = EngineMySQL, 3306, SSL{Mode: SSLRequire}, labelStg
		saved := f.saveWithPassword(&c)
		f.driver.script = func(fc *fakeConn) {
			rows := [][]Value{{text(privs)}}
			if privs == "" {
				rows = [][]Value{{{}}}
			}
			fc.script(myRolePrivilegeSQL, &fakeScript{cols: []ResultColumn{{Name: "p"}}, rows: rows})
		}
		_, err := f.svc.AgentQuery(t.Context(), &AgentInput{Connection: saved.ID, WorkspaceID: testWS, SessionID: agentSession, SQL: selectOne})
		if refused {
			wantRefused(t, err, "role")
		} else if err != nil {
			t.Errorf("privileges %q: %v", privs, err)
		}
	}
}

// The schema tool and the card of a write check the role too.
func TestFug296RoleGateAppliesToSchemaAndExecute(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.relabel(labelStg)
	a.driver.script = func(c *fakeConn) {
		c.script(pgRolePrivilegeSQL, &fakeScript{cols: []ResultColumn{{Name: "p"}}, rows: [][]Value{{{Kind: KindBool, Bool: true}}}})
	}
	_, err := a.svc.AgentSchema(t.Context(), &AgentSchemaInput{Connection: a.conn.ID, WorkspaceID: testWS})
	wantRefused(t, err, "role")
	p := newFakeApprover()
	_, err = a.execute(p, deleteOne)
	wantRefused(t, err, "role")
	if p.asked() != 0 {
		t.Fatal("a powerful role reached a card")
	}
}

// Any edit of the connection while the user decides, not only a label change,
// voids the approval.
func TestFug296ExecuteAnyEditOfTheConnectionVoidsTheApproval(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.scriptEstimate()
	p := newFakeApprover()
	p.onApprove = func() {
		a.clk.Advance(time.Second)
		c := a.conn
		c.Comment = "edited while the card was open"
		a.conn = a.saveWithPassword(&c)
	}
	_, err := a.execute(p, deleteOne)
	wantRefused(t, err, "changed")
	if a.reached(deleteOne) || p.claims != 0 {
		t.Fatal("the write ran, or the approval was spent, after the connection was edited")
	}
}

// The cap is eight statements at once: the ninth call is refused, not queued.
func TestFug296NinthConcurrentStatementIsRefused(t *testing.T) {
	t.Parallel()
	if AgentMaxConcurrent != 8 {
		t.Fatalf("AgentMaxConcurrent = %d, want 8", AgentMaxConcurrent)
	}
	a := newAgentFixture(t)
	gate := make(chan struct{})
	started := make(chan struct{}, AgentMaxConcurrent+1)
	a.driver.script = func(c *fakeConn) {
		c.script("SELECT blocked", &fakeScript{block: gate, started: started})
	}
	var running sync.WaitGroup
	for range 8 {
		running.Add(1)
		supervise.Go(t.Context(), "test.agent-blocked", func(ctx context.Context) error {
			defer running.Done()
			_, err := a.svc.AgentQuery(ctx, a.in("SELECT blocked"))
			if err != nil {
				t.Errorf("a call under the cap failed: %v", err)
			}
			return nil
		})
	}
	for range 8 {
		<-started
	}
	_, err := a.query(selectOne)
	wantCode(t, err, errcode.Unavailable)
	close(gate)
	running.Wait()
}

// The estimate of a write runs on its own connection inside READ ONLY, rolled
// back, with a plain EXPLAIN; MySQL makes none before the user decides.
func TestFug296EstimateRunsInsideReadOnlyOnPostgresAndNotAtAllOnMySQL(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.scriptEstimate()
	if _, err := a.execute(newFakeApprover(), deleteOne); err != nil {
		t.Fatal(err)
	}
	want := []string{sqlBeginRO, sqlSetLocal, pgRolePrivilegeSQL, "EXPLAIN (FORMAT JSON) " + deleteOne, sqlRollback}
	found := false
	for _, conn := range a.seen() {
		found = found || strings.Join(conn, "|") == strings.Join(want, "|")
	}
	if !found {
		t.Fatalf("no connection ran the estimate inside READ ONLY: %v", a.seen())
	}

	f := newFixture(t)
	c := pgConn("my-estimate")
	c.Engine, c.Port, c.SSL = EngineMySQL, 3306, SSL{Mode: SSLRequire}
	saved := f.saveWithPassword(&c)
	p := newFakeApprover()
	if _, err := f.svc.AgentExecute(t.Context(), &AgentExecuteInput{AgentInput: AgentInput{Connection: saved.ID, WorkspaceID: testWS, SessionID: agentSession, SQL: deleteOne}, Approver: p}); err != nil {
		t.Fatal(err)
	}
	if p.cards[0].EstimatedRows != -1 {
		t.Fatalf("MySQL estimated %d rows before approval", p.cards[0].EstimatedRows)
	}
	for _, conn := range func() [][]string {
		f.driver.mu.Lock()
		defer f.driver.mu.Unlock()
		var out [][]string
		for _, fc := range f.driver.conns {
			out = append(out, fc.executed())
		}
		return out
	}() {
		for _, sql := range conn {
			if strings.Contains(sql, "EXPLAIN") {
				t.Fatalf("MySQL ran %q before approval", sql)
			}
		}
	}
}

// Index maintenance persists through READ ONLY, so those functions are denied.
func TestFug296PostgresDeniesIndexMaintenance(t *testing.T) {
	t.Parallel()
	wantAllRefused(t, EnginePostgres, checkRead,
		"SELECT brin_summarize_new_values('i'::regclass)", "SELECT brin_desummarize_range('i'::regclass, 1)",
		"SELECT brin_summarize_range('i'::regclass, 1)", `SELECT "BRIN_SUMMARIZE_NEW_VALUES"('i')`, "SELECT gin_clean_pending_list('i'::regclass)",
		"SELECT pg_catalog.gin_clean_pending_list('i')",
	)
}

// A role that cannot be read is treated as powerful: refused off dev, a note on dev.
func TestFug296UnreadableRoleIsRefusedOffDevAndNotedOnDev(t *testing.T) {
	t.Parallel()
	for label, refused := range map[string]bool{labelDev: false, labelStg: true, labelProd: true} {
		a := newAgentFixture(t)
		a.relabel(label)
		a.driver.script = func(c *fakeConn) {
			c.script(pgRolePrivilegeSQL, &fakeScript{err: errcode.New(errcode.Internal, "cannot read the role")})
		}
		res, err := a.query(selectOne)
		if refused {
			wantRefused(t, err, "role")
			continue
		}
		if err != nil || res.RoleNote != noteRoleUnread {
			t.Fatalf("dev with an unreadable role = %+v, %v", res, err)
		}
	}
}

// A column the server traced to a view, a materialized view or a system relation is
// not a column of an ordinary table, so it is masked on a connection that has
// sensitive patterns, whatever the statement names.
func TestFug296ColumnsTracedToOtherRelationsAreMasked(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	c := a.conn
	c.SensitiveColumns = []string{"*.orders.secret_col"}
	a.conn = a.saveWithPassword(&c)
	for kind, schema := range map[string]string{"v": schemaPublic, "m": schemaPublic, "f": schemaPublic, "r": "pg_catalog", "r2": "information_schema"} {
		relKind := kind[:1]
		sql := "SELECT * FROM rel_" + kind
		a.scriptRows(sql, []ResultColumn{{Name: "c", SourceSchema: schema, SourceTable: "rel", SourceColumn: "c", SourceRelKind: relKind}}, text("hunter-two"))
		if got := a.firstCell(sql); got != maskedC {
			t.Errorf("a column traced to relkind %s in %s = %q", relKind, schema, got)
		}
	}
	a.scriptRows(plainSQL, []ResultColumn{{Name: "c", SourceSchema: schemaPublic, SourceTable: plainTable, SourceColumn: "c", SourceRelKind: "r"}}, text(visibleCell))
	if got := a.firstCell(plainSQL); got != visibleCell {
		t.Errorf("a column of an ordinary table = %q", got)
	}
}

// A failed read of the active roles' grants is a powerful role, on both engines.
func TestFug296MySQLFailedRoleGrantsReadIsPowerful(t *testing.T) {
	t.Parallel()
	failure := &fakeScript{err: errcode.New(errcode.Internal, "cannot read grants")}
	direct := &fakeScript{cols: []ResultColumn{{Name: "p"}}, rows: [][]Value{{text("SELECT")}}}
	for name, script := range map[string]func(*fakeConn){
		"mysql": func(c *fakeConn) {
			c.script(myRolePrivilegeSQL, direct)
			c.script("SELECT CURRENT_ROLE()", &fakeScript{cols: []ResultColumn{{Name: "r"}}, rows: [][]Value{{text("`r`@`%`")}}})
			c.script("SHOW GRANTS FOR CURRENT_USER() USING `r`@`%`", failure)
		},
		flavorMaria: func(c *fakeConn) {
			c.script(myRolePrivilegeSQL, direct)
			c.script("SELECT VERSION()", &fakeScript{cols: []ResultColumn{{Name: "v"}}, rows: [][]Value{{text("11.8.10-MariaDB")}}})
			c.script("SELECT ROLE_NAME FROM information_schema.APPLICABLE_ROLES", failure)
		},
	} {
		f := newFixture(t)
		c := pgConn("my-" + name)
		c.Engine, c.Port, c.SSL, c.EnvLabel = EngineMySQL, 3306, SSL{Mode: SSLRequire}, labelStg
		saved := f.saveWithPassword(&c)
		f.driver.script = script
		_, err := f.svc.AgentQuery(t.Context(), &AgentInput{Connection: saved.ID, WorkspaceID: testWS, SessionID: agentSession, SQL: selectOne})
		if errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
			t.Errorf("%s: a failed read of the role's grants = %v, want a refusal", name, err)
		}
	}
}
