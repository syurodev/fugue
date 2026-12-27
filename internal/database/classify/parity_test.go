package classify

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"flag"
	"go/ast"
	goparser "go/parser"
	gotoken "go/token"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"unicode/utf8"
)

// The Rust port (core/crates/sqlclassify) is held to this package: parityFile is
// what this package says about every string of these tests, the shared split
// table and seeded random lines, and the port must say the same. FuzzRustParity
// compares the two on generated input.
const parityFile = "../../../core/crates/sqlclassify/testdata/parity.json"

var _ = flag.Bool("update-parity", false, "rewrite the classifier vectors the Rust port reads")

type portStatement struct {
	Start   int    `json:"a,omitempty"`
	End     int    `json:"b,omitempty"`
	Kind    Kind   `json:"k"`
	Verb    string `json:"v,omitempty"`
	NoWhere bool   `json:"w,omitempty"`
	Paren   bool   `json:"p,omitempty"`
	Mutates bool   `json:"m,omitempty"`
	Alters  bool   `json:"l,omitempty"`
}

type portReading struct {
	Statements []portStatement `json:"s,omitempty"`
	Denied     string          `json:"d,omitempty"`
	Redacted   *string         `json:"r,omitempty"`
}

type portVector struct {
	SQL string      `json:"sql"`
	PG  portReading `json:"pg"`
	My  portReading `json:"my"`
}

// portSecret stands for the secret scanner of the host.
func portSecret(s string) bool { return strings.Contains(s, "AKIAABCDEFGHIJKLMNOP") }

func portRead(sql string, d Dialect) portReading {
	var r portReading
	for _, st := range Split(sql, d) {
		r.Statements = append(r.Statements, portStatement{
			Start: st.Start, End: st.End, Kind: st.Kind, Verb: st.Verb, NoWhere: slices.Contains(st.Warnings, WarnNoWhere),
			Paren: st.Parenthesized, Mutates: st.Mutating(), Alters: st.AltersSession(),
		})
	}
	r.Denied = Denied(sql, d)
	if out, changed := Redact(sql, d, portSecret); changed {
		r.Redacted = &out
	}
	return r
}

// testStrings are the string literals of the Go tests of the classifier and of
// the agent policy built on it, so that a new case there reaches the port.
func testStrings(t *testing.T) []string {
	t.Helper()
	files, err := filepath.Glob("*_test.go")
	if err != nil {
		t.Fatalf("glob: %v", err)
	}
	var out []string
	for _, file := range append(files, "../agent_policy_test.go", "../agent_hardening_test.go") {
		if file == "parity_test.go" || strings.HasPrefix(file, "rust_") {
			continue
		}
		parsed, err := goparser.ParseFile(gotoken.NewFileSet(), file, nil, 0)
		if err != nil {
			t.Fatalf("parse %s: %v", file, err)
		}
		ast.Inspect(parsed, func(n ast.Node) bool {
			if lit, ok := n.(*ast.BasicLit); ok && lit.Kind == gotoken.STRING {
				if s, err := strconv.Unquote(lit.Value); err == nil {
					out = append(out, s)
				}
			}
			return true
		})
	}
	return out
}

// The names of the agent denylist, one text each, so that an entry lost on
// either side shows. A pg_* name is read as a catalog, not called: the rule for
// called pg_* functions would deny it whatever the table says.
const (
	portDeniedNames = "loread lowrite copy set_config current_setting ts_stat ts_rewrite connectby xpath_table " +
		"gin_clean_pending_list dblink_x query_to_xml_x table_to_xml_x cursor_to_xml_x schema_to_xml_x database_to_xml_x crosstab_x lo_x brin_x"
	portDeniedCatalogs = "pg_authid pg_shadow pg_settings pg_stats pg_stats_ext pg_stats_ext_exprs pg_statistic pg_statistic_ext " +
		"pg_statistic_ext_data pg_user_mapping pg_user_mappings pg_subscription pg_file_settings pg_hba_file_rules pg_ident_file_mappings " +
		"pg_sleep_x pg_advisory_x pg_try_advisory_x pg_ls_x pg_read_x pg_stat_file_x pg_logdir_ls_x pg_replication_x pg_logical_x pg_terminate_x pg_cancel_x"
	portSafeNames = "pg_typeof pg_basetype pg_size_pretty pg_size_bytes pg_column_size pg_column_compression pg_relation_size " +
		"pg_total_relation_size pg_table_size pg_indexes_size pg_database_size pg_get_viewdef pg_get_indexdef pg_get_constraintdef " +
		"pg_get_functiondef pg_get_triggerdef pg_get_ruledef pg_get_statisticsobjdef pg_get_expr pg_get_userbyid pg_get_serial_sequence " +
		"pg_get_function_arguments pg_get_function_identity_arguments pg_get_function_result pg_encoding_to_char pg_char_to_encoding " +
		"pg_is_in_recovery pg_postmaster_start_time pg_backend_pid pg_conf_load_time pg_trigger_depth pg_my_temp_schema pg_has_role " +
		"pg_table_is_visible pg_type_is_visible pg_function_is_visible pg_operator_is_visible pg_opclass_is_visible " +
		"pg_collation_is_visible pg_conversion_is_visible pg_describe_object pg_identify_object pg_relation_is_updatable " +
		"pg_column_is_updatable pg_input_is_valid pg_input_error_info pg_reload_conf pg_notify pg_switch_wal"
	portDeniedMyNames = "load_file outfile dumpfile sleep benchmark sys_exec sys_eval get_lock release_lock release_all_locks " +
		"master_pos_wait master_gtid_wait source_pos_wait wait_for_executed_gtid_set wait_until_sql_thread_after_gtids global_priv " +
		"password_history slave_master_info replica_master_info slave_relay_log_info column_statistics column_stats table_stats " +
		"index_stats sys_x service_get_x mysql.user mysql.servers"
)

func portTables() []string {
	var out []string
	for _, name := range strings.Fields(portDeniedNames + " " + portSafeNames + " " + portDeniedMyNames) {
		out = append(out, "SELECT "+name+"(1)")
	}
	for _, name := range strings.Fields(portDeniedCatalogs) {
		out = append(out, "SELECT * FROM "+name)
	}
	return append(out, "SELECT 1 FOR KEY SHARE", "SELECT 1 FOR NO KEY UPDATE", "SELECT * FROM information_schema.user_mapping_options")
}

// portBuilt are the cases the tests build from parts.
func portBuilt() []string {
	var out []string
	for _, num := range gluedNumbers() {
		for _, tail := range strings.Split("INTO @v|INTO OUTFILE '/tmp/x'|FOR UPDATE|FOR SHARE|LOCK IN SHARE MODE", "|") {
			out = append(out, "SELECT "+num+tail)
		}
	}
	for _, b := range dashBytes() {
		out = append(out, hiddenWrite(b), "SELECT 7 --"+string([]byte{b})+"'\n INTO TEMP v\n--'")
	}
	for _, name := range []string{
		"pg_read_file", "PG_Sleep", "lo_import", "dblink_exec", "set_config", "pg_typeof", "pg_size_pretty", "pg_class",
		"pg_stats", "load_file", "sleep", "sys_eval", "mysql.user", "information_schema.column_statistics",
	} {
		for _, form := range []string{
			"SELECT %('x')", "SELECT \"%\"('x')", "SELECT pg_catalog.%('x')", "SELECT `%`('x')", "SELECT /* c */ % ('x')",
			"SELECT * FROM %", "SHOW %", "SELECT U&\"%\"('x')",
		} {
			out = append(out, strings.Replace(form, "%", name, 1))
		}
	}
	return append(out,
		"SHOW ALL", "SHOW data_directory", "SHOW ssl_key_file", "SHOW search_path", "SHOW GRANTS FOR u", "SHOW CREATE USER u",
		"SHOW CREATE "+"TABLE t", "SELECT * FROM `mysql`.`user`", "SELECT * FROM mysql . servers", "LOAD DATA LOCAL INFILE 'x' INTO TABLE t",
		`SELECT U&"pg\005fread\+00005ffile"('x')`, `SELECT U&"pg!005fsleep" UESCAPE '!' (1)`, `SELECT U&"a\d800"('x')`, `SELECT U&"a\00`,
		"SELECT E'a'\n'\\'' , \"pg_read_file\" /*'*/ ('/etc/passwd')", `SELECT U&"pg_reload_conf" UESCAPE '!' ()`,
		`SELECT U&"!0070g_read_file" UESCAPE E'!' ('/etc/passwd')`, `SELECT "load_file"('/etc/passwd')`, `SELECT * FROM "mysql"."user"`,
		`SELECT \NINTO OUTFILE '/tmp/x'`, `SELECT 1 FROM t WHERE a <=> \NFOR UPDATE`,
		// Found by the fuzz: a continued string the two read apart.
		"E''\n'\\'pg_(00000", "SELECT paſſword 'x'", "CREATE ROLE u \"paſſword\" 'x'", "SELECT $é$a$é$, $1$2", "SELECT 'é\\é', 'a",
	)
}

// portAtoms are what the random lines are made of: what opens, closes and
// disguises.
func portAtoms() []string {
	return []string{
		"SELECT", "select", "INTO", "FOR", "UPDATE", "DELETE", "FROM", "WHERE", "WITH", "AS", "EXPLAIN", "ANALYZE", "DESCRIBE", "DESC",
		"SET", "SHOW", "BEGIN", "COMMIT", "ROLLBACK", "PREPARED", "NAMES", "PASSWORD", "IDENTIFIED", "BY", "USING", "REPLACE", "ALTER",
		"LOCK", "IN", "SHARE", "MODE", "VALUES", "TABLE", "INSERT", "INTO", "LOAD", "DATA", "UESCAPE", "U", "E", "N", "_utf8mb4",
		"'", "'", "\"", "\"", "`", "\\", "$", "$a$", "$$", "--", "--", "#", "/*", "*/", "/*!", "(", ")", ";", ";", ",", "=", "||", "|",
		"&", ".", "1", "1.e", "1e+", "0x1F", "0b1", ".5", "x", "t", " ", " ", " ", "\n", "\r", "\t", "\x0b", "é", "ſ", "\u00a0",
		"pg_read_file", "pg_sleep", "pg_size_pretty", "mysql", "user", "sleep", "outfile", "AKIAABCDEFGHIJKLMNOP", "password=", "://u:p@h",
		"'a'", "\"a\"", "'hunter2'",
	}
}

// portRandom are the same on every run: a seeded hash picks the atoms.
func portRandom(n int) []string {
	atoms := portAtoms()
	draw, state := 0, sha256.Sum256([]byte("FUG-672"))
	next := func(limit int) int {
		if draw == len(state) {
			state, draw = sha256.Sum256(state[:]), 0
		}
		draw += 2
		return (int(state[draw-2])<<8 | int(state[draw-1])) % limit
	}
	out := make([]string, n)
	for i := range out {
		var b strings.Builder
		for range 1 + next(14) {
			b.WriteString(atoms[next(len(atoms))])
			if next(3) != 0 {
				b.WriteByte(' ')
			}
		}
		out[i] = b.String()
	}
	return out
}

func portVectors(t *testing.T) []portVector {
	t.Helper()
	corpus := append(testStrings(t), portBuilt()...)
	corpus = append(corpus, portTables()...)
	for _, c := range loadSplitCases(t) {
		corpus = append(corpus, c.SQL)
	}
	corpus = append(corpus, portRandom(1800)...)
	seen := map[string]bool{}
	var out []portVector
	for _, sql := range corpus {
		// The port cannot be given invalid UTF-8, and it leaves nothing with a
		// NUL byte proven (its own tests).
		if seen[sql] || !utf8.ValidString(sql) || strings.ContainsRune(sql, 0) {
			continue
		}
		seen[sql] = true
		out = append(out, portVector{SQL: sql, PG: portRead(sql, Postgres), My: portRead(sql, MySQL)})
	}
	return out
}

func TestParityVectorsAreCurrent(t *testing.T) {
	t.Parallel()
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	buf.WriteString("[\n")
	for i, v := range portVectors(t) {
		if i > 0 {
			buf.WriteString(",")
		}
		if err := enc.Encode(v); err != nil {
			t.Fatalf("encode: %v", err)
		}
	}
	buf.WriteString("]\n")
	if flag.Lookup("update-parity").Value.String() == "true" {
		if err := os.WriteFile(parityFile, buf.Bytes(), 0o600); err != nil {
			t.Fatalf("write: %v", err)
		}
	}
	current, err := os.ReadFile(parityFile)
	if err != nil {
		t.Fatalf("read: %v", err)
	}
	if !bytes.Equal(current, buf.Bytes()) {
		t.Fatal("the vectors the Rust port reads are stale: run this test with -update-parity")
	}
}
