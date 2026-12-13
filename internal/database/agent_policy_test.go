package database

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// policyCase is one statement and what layers 1 to 3 do with it.
type policyCase struct {
	name   string
	engine Engine
	sql    string
}

func wantRefused(t *testing.T, err error, contains string) {
	t.Helper()
	if errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
		t.Fatalf("error = %v, want %s", err, errcode.DatabaseAgentRefused)
	}
	if contains != "" && !strings.Contains(err.Error(), contains) {
		t.Fatalf("error %q does not name %q", err, contains)
	}
}

// Layer 1: more than one statement is refused, whatever the second one is.
func TestFug296OneStatementOnly(t *testing.T) {
	t.Parallel()
	for _, c := range []policyCase{
		{"two selects", EnginePostgres, "SELECT 1; SELECT 2"},
		{"select then delete", EnginePostgres, "SELECT 1; DELETE FROM t"},
		{"smuggle after comment", EnginePostgres, "SELECT 1 /* ; */ ; DROP TABLE t"},
		{"mysql two statements", EngineMySQL, "SELECT 1; UPDATE t SET a = 1"},
		{caseEmpty, EnginePostgres, "  "},
		{"only a comment", EngineMySQL, "-- nothing"},
		{"nul byte", EnginePostgres, "SELECT 1\x00"},
		{"bad utf8", EnginePostgres, "SELECT '\xff'"},
	} {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			_, err := checkRead(c.sql, c.engine)
			wantRefused(t, err, "")
		})
	}
	// A trailing semicolon and a trailing comment are still one statement.
	for _, sql := range []string{"SELECT 1;", "SELECT 1; -- done", "SELECT 1 ;  /* x */"} {
		if _, err := checkRead(sql, EnginePostgres); err != nil {
			t.Errorf("checkRead(%q) = %v", sql, err)
		}
	}
	_, err := checkRead(strings.Repeat("x", MaxAgentSQLBytes+1), EnginePostgres)
	wantRefused(t, err, "too large")
}

// Layer 2: only read kinds pass, and a statement the classifier cannot prove is
// refused on every tool, however harmless it looks.
func TestFug296KindAllowlist(t *testing.T) {
	t.Parallel()
	allowed := []policyCase{
		{caseSelect, EnginePostgres, "SELECT * FROM t"},
		{"paren select", EnginePostgres, "(SELECT 1) UNION (SELECT 2)"},
		{"with select", EnginePostgres, "WITH x AS (SELECT 1) SELECT * FROM x"},
		{"table", EnginePostgres, "TABLE t"},
		{"values", EnginePostgres, "VALUES (1), (2)"},
		{"show", EnginePostgres, "SHOW search_path"},
		{"mysql show", EngineMySQL, "SHOW TABLES"},
		{"mysql describe", EngineMySQL, "DESCRIBE t"},
		{"mysql desc", EngineMySQL, "DESC t"},
	}
	for _, c := range allowed {
		if _, err := checkRead(c.sql, c.engine); err != nil {
			t.Errorf("%s: %v", c.name, err)
		}
	}
	refused := []policyCase{
		{"insert", EnginePostgres, sqlInsertT},
		{caseUpdate, EngineMySQL, "UPDATE t SET a = 1"},
		{"delete", EnginePostgres, sqlDeleteT},
		{"ddl", EnginePostgres, "DROP TABLE t"},
		{"cte with delete", EnginePostgres, "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d"},
		{"cte with insert nested", EnginePostgres, "WITH a AS (WITH b AS (INSERT INTO t VALUES (1) RETURNING 1) SELECT * FROM b) SELECT * FROM a"},
		{"cte with update mysql", EngineMySQL, "WITH x AS (SELECT 1) UPDATE t SET a = 1"},
		{"select for update", EnginePostgres, "SELECT * FROM t FOR UPDATE"},
		{"select into", EnginePostgres, "SELECT * INTO copy FROM t"},
		{"select into outfile", EngineMySQL, "SELECT * FROM t INTO OUTFILE '/tmp/x'"},
		{"select into var", EngineMySQL, "SELECT 1 INTO @a"},
		{"explain analyze delete", EnginePostgres, "EXPLAIN ANALYZE DELETE FROM t"},
		{"set", EnginePostgres, "SET statement_timeout = 0"},
		{"reset", EnginePostgres, sqlResetAll},
		{"discard", EnginePostgres, "DISCARD ALL"},
		{"prepare", EnginePostgres, "PREPARE p AS DELETE FROM t"},
		{"execute", EnginePostgres, "EXECUTE p"},
		{"call", EngineMySQL, sqlCall},
		{"do", EnginePostgres, "DO $$ BEGIN DELETE FROM t; END $$"},
		{"set statement", EngineMySQL, "SET STATEMENT max_statement_time=1 FOR SELECT 1"},
		{"set names", EngineMySQL, sqlSetNames},
		{"begin", EnginePostgres, "BEGIN"},
		{"use", EngineMySQL, "USE other"},
		{"copy", EnginePostgres, "COPY t TO PROGRAM 'id'"},
		{"load data", EngineMySQL, "LOAD DATA INFILE '/etc/passwd' INTO TABLE t"},
		{"mysql executable comment", EngineMySQL, "SELECT 1 /*!50000 INTO OUTFILE '/tmp/x' */"},
		{"mariadb executable comment", EngineMySQL, "SELECT /*M! SLEEP(5) */ 1"},
		{"unterminated string", EnginePostgres, "SELECT 'abc"},
		{"unterminated comment", EngineMySQL, "SELECT 1 /* x"},
	}
	for _, c := range refused {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			_, err := checkRead(c.sql, c.engine)
			wantRefused(t, err, "")
		})
	}
}

// pgVariants are the ways one PostgreSQL function name may be written.
func pgVariants(name string) []string {
	return []string{
		"SELECT " + name + "('x')",
		"SELECT " + strings.ToUpper(name) + "('x')",
		"SELECT " + strings.ToUpper(name[:1]) + name[1:] + "('x')",
		`SELECT "` + name + `"('x')`,
		"SELECT pg_catalog." + name + "('x')",
		`SELECT "pg_catalog"."` + name + `"('x')`,
		"SELECT /* c */ " + name + " /* c */ ('x')",
		"SELECT\n" + name + "\t('x')",
		"SELECT * FROM " + name + "('x')",
		`SELECT U&"` + strings.Replace(name, "_", `\005f`, 1) + `"('x')`,
	}
}

// Layer 3: every denylisted PostgreSQL name is refused outside strings and
// comments, in any case, quoted or schema-qualified, and each tool applies it.
func TestFug296DenylistPostgres(t *testing.T) {
	t.Parallel()
	for _, name := range []string{
		"pg_read_file", "pg_read_binary_file", "pg_ls_dir", "pg_stat_file", "lo_import", "lo_export", "lo_get",
		"dblink", "dblink_exec", "dblink_connect", "pg_sleep", "pg_sleep_for", "pg_sleep_until", "set_config", "current_setting",
		"pg_terminate_backend", "pg_cancel_backend", "query_to_xml", "query_to_xml_and_xmlschema", "pg_logdir_ls", "pg_notify",
		"pg_advisory_lock", "pg_advisory_xact_lock", "pg_try_advisory_lock", "pg_ls_logdir", "lo_open", "lowrite",
		"table_to_xml", "pg_reload_conf", "pg_authid", "pg_shadow",
	} {
		for _, sql := range pgVariants(name) {
			for tool, c := range map[string]struct {
				check func(string, Engine) (classify.Statement, error)
				sql   string
			}{
				"query":   {checkRead, sql},
				"explain": {checkExplain, sql},
				"execute": {checkWrite, "INSERT INTO t " + sql},
			} {
				if _, err := c.check(c.sql, EnginePostgres); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
					t.Errorf("%s(%q) = %v, want a refusal", tool, c.sql, err)
				}
			}
		}
	}
}

func TestFug296DenylistMySQL(t *testing.T) {
	t.Parallel()
	for _, name := range []string{"load_file", "sleep", "benchmark", "sys_exec", "sys_eval", "get_lock", "release_lock", "master_pos_wait"} {
		for _, sql := range []string{
			"SELECT " + name + "(1)", "SELECT " + strings.ToUpper(name) + "(1)", "SELECT `" + name + "`(1)",
			"SELECT /* c */ " + name + " (1)", "SELECT # c\n" + name + "(1)", "SELECT -- c\n" + name + "(1)",
		} {
			if _, err := checkRead(sql, EngineMySQL); errcode.CodeOf(err) != errcode.DatabaseAgentRefused {
				t.Errorf("checkRead(%q) = %v, want a refusal", sql, err)
			}
		}
	}
	for _, sql := range []string{
		"SELECT 1 INTO OUTFILE '/tmp/x'", "SELECT 1 INTO DUMPFILE '/tmp/x'", "select 1 into  outfile '/tmp/x'",
		"SELECT 1 FROM t INTO `OUTFILE` '/x'",
	} {
		_, err := checkRead(sql, EngineMySQL)
		wantRefused(t, err, "")
	}
}

// A name inside a string or a comment is data, not a call: it does not trip the
// denylist, and the statement is judged by what it does.
func TestFug296DenylistIgnoresStringsAndComments(t *testing.T) {
	t.Parallel()
	for _, c := range []policyCase{
		{"string", EnginePostgres, "SELECT 'pg_read_file' AS note"},
		{"dollar string", EnginePostgres, "SELECT $$pg_sleep(10)$$"},
		{"comment", EnginePostgres, "SELECT 1 -- pg_read_file('x')"},
		{"block comment", EnginePostgres, "SELECT /* lo_import */ 1"},
		{"mysql string", EngineMySQL, "SELECT 'load_file(1)'"},
		{"mysql comment", EngineMySQL, "SELECT 1 # sleep(5)"},
		{"pg name of another engine", EnginePostgres, "SELECT sleep FROM t"},
		{"mysql name of another engine", EngineMySQL, "SELECT pg_sleep FROM t"},
	} {
		if _, err := checkRead(c.sql, c.engine); err != nil {
			t.Errorf("%s: %v", c.name, err)
		}
	}
}

// fugue_db_explain: the host builds the prefix and takes no option.
func TestFug296ExplainRefusals(t *testing.T) {
	t.Parallel()
	for _, c := range []policyCase{
		{"analyze in parens", EnginePostgres, "(ANALYZE) DELETE FROM t"},
		{"analyze in parens select", EnginePostgres, "(ANALYZE, BUFFERS) SELECT 1"},
		{"leading analyze", EnginePostgres, "ANALYZE UPDATE t SET a = 1"},
		{"leading analyze table", EngineMySQL, "ANALYZE TABLE t"},
		{"comment then analyze", EnginePostgres, "/* x */ ANALYZE DELETE FROM t"},
		{"explain of a write", EnginePostgres, sqlDeleteT},
		{"explain of an update", EngineMySQL, "UPDATE t SET a = 1"},
		{"explain of explain", EnginePostgres, "EXPLAIN SELECT 1"},
		{"parenthesized select", EnginePostgres, "(SELECT 1)"},
		{"show", EngineMySQL, "SHOW TABLES"},
		{"two statements", EnginePostgres, "SELECT 1; DELETE FROM t"},
		{"denied function", EnginePostgres, "SELECT pg_sleep(100)"},
	} {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			_, err := checkExplain(c.sql, c.engine)
			wantRefused(t, err, "")
		})
	}
	for _, c := range []policyCase{
		{caseSelect, EnginePostgres, "SELECT * FROM t WHERE a = 1"},
		{"with", EngineMySQL, "WITH x AS (SELECT 1) SELECT * FROM x"},
		{"values", EnginePostgres, "VALUES (1)"},
	} {
		if _, err := checkExplain(c.sql, c.engine); err != nil {
			t.Errorf("%s: %v", c.name, err)
		}
	}
}

// fugue_db_execute takes writes and DDL only, and none that reach the server's
// files or programs.
func TestFug296ExecuteKinds(t *testing.T) {
	t.Parallel()
	for _, c := range []policyCase{
		{"insert", EnginePostgres, sqlInsertT},
		{caseUpdate, EngineMySQL, "UPDATE t SET a = 1 WHERE id = 2"},
		{"ddl", EnginePostgres, "CREATE INDEX t_idx ON t (id)"},
		{"truncate", EngineMySQL, "TRUNCATE t"},
	} {
		if _, err := checkWrite(c.sql, c.engine); err != nil {
			t.Errorf("%s: %v", c.name, err)
		}
	}
	for _, c := range []policyCase{
		{caseSelect, EnginePostgres, "SELECT 1"},
		{"copy program", EnginePostgres, "COPY t FROM PROGRAM 'id'"},
		{"load data", EngineMySQL, "LOAD DATA INFILE '/etc/passwd' INTO TABLE t"},
		{"load extension", EnginePostgres, "LOAD '/tmp/x.so'"},
		{"two", EnginePostgres, "DELETE FROM t; DELETE FROM u"},
		{"set", EnginePostgres, "SET ROLE admin"},
		{"call", EngineMySQL, sqlCall},
		{"do", EnginePostgres, sqlDoBlock},
		{"commit", EnginePostgres, "COMMIT"},
		{"write with a denied function", EnginePostgres, "INSERT INTO t SELECT pg_read_file('/etc/passwd')"},
		{"write that sleeps", EngineMySQL, "UPDATE t SET a = SLEEP(30)"},
		{"insert into outfile", EngineMySQL, "SELECT 1 INTO OUTFILE '/tmp/x'"},
	} {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			_, err := checkWrite(c.sql, c.engine)
			wantRefused(t, err, "")
		})
	}
}

// The text shown on a card makes control and bidi characters visible and cannot
// be used to forge an escape.
func TestFug296VisibleSQL(t *testing.T) {
	t.Parallel()
	got := visibleSQL("DELETE FROM t -- \u202e ok\u0000\n\tx \\u{0041} \\ n")
	want := "DELETE FROM t -- \\u{202E} ok\\u{0000}\n\tx \\\\u{0041} \\ n"
	if got != want {
		t.Fatalf("visibleSQL = %q, want %q", got, want)
	}
	if visibleSQL("plain ünïcode") != "plain ünïcode" {
		t.Fatal("ordinary text changed")
	}
}

// An approval is for one statement, one connection and one session.
func TestFug296DigestBindsStatementConnectionAndSession(t *testing.T) {
	t.Parallel()
	base := AgentDigest("s1", "c1", "DELETE FROM t WHERE id = 1")
	seen := map[string]string{base: "base"}
	for name, d := range map[string]string{
		"sql":            AgentDigest("s1", "c1", "DELETE FROM t WHERE id = 2"),
		"sql whitespace": AgentDigest("s1", "c1", "DELETE FROM t WHERE id = 1 "),
		"connection":     AgentDigest("s1", "c2", "DELETE FROM t WHERE id = 1"),
		"session":        AgentDigest("s2", "c1", "DELETE FROM t WHERE id = 1"),
		"shifted fields": AgentDigest("s1c", "1", "DELETE FROM t WHERE id = 1"),
	} {
		if prev, dup := seen[d]; dup {
			t.Errorf("%s has the digest of %s", name, prev)
		}
		seen[d] = name
	}
	if AgentDigest("s1", "c1", "DELETE FROM t WHERE id = 1") != base {
		t.Error("the digest is not stable")
	}
}
