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
	for _, file := range append(files, "../agent_policy_test.go") {
		if file == "parity_test.go" || file == "rust_fuzz_test.go" {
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
		"SELECT paſſword 'x'", "CREATE ROLE u \"paſſword\" 'x'", "SELECT $é$a$é$, $1$2", "SELECT 'é\\é', 'a",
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
