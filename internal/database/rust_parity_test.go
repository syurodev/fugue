package database

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"flag"
	"go/ast"
	goparser "go/parser"
	gotoken "go/token"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// The Rust port (core/crates/database) is held to this package: urlVectorsFile is
// what parseURL reads of each URL and ruleVectorsFile what normalize makes of
// each draft connection, over the cases of url_test.go and seeded random input.
const (
	urlVectorsFile  = "../../core/crates/database/testdata/url.json"
	ruleVectorsFile = "../../core/crates/database/testdata/rules.json"
)

var _ = flag.Bool("update-database-parity", false, "rewrite the vectors the Rust database port reads")

type urlVector struct {
	URL string `json:"url"`
	// Refused is set when parseURL refuses, or when a part it read is not
	// UTF-8, which no answer of the host could carry.
	Refused  bool   `json:"refused,omitempty"`
	Engine   Engine `json:"engine,omitempty"`
	Host     string `json:"host,omitempty"`
	Port     int    `json:"port,omitempty"`
	Database string `json:"database,omitempty"`
	User     string `json:"user,omitempty"`
	// Password is made up by the generator.
	Password []byte  `json:"password,omitempty"`
	Mode     SSLMode `json:"mode,omitempty"`
	CA       string  `json:"ca,omitempty"`
	Cert     string  `json:"cert,omitempty"`
	Key      string  `json:"key,omitempty"`
}

type ruleDraft struct {
	Name     string   `json:"name,omitempty"`
	Engine   Engine   `json:"engine,omitempty"`
	Host     string   `json:"host,omitempty"`
	Port     int      `json:"port,omitempty"`
	Database string   `json:"database,omitempty"`
	User     string   `json:"user,omitempty"`
	Auth     Auth     `json:"auth,omitempty"`
	SaveMode SaveMode `json:"save_mode,omitempty"`
	Mode     SSLMode  `json:"mode,omitempty"`
	CA       string   `json:"ca,omitempty"`
	Cert     string   `json:"cert,omitempty"`
	Key      string   `json:"key,omitempty"`
	Env      string   `json:"env,omitempty"`
	Color    string   `json:"color,omitempty"`
	Comment  string   `json:"comment,omitempty"`
	Filter   []string `json:"filter,omitempty"`
	Columns  []string `json:"columns,omitempty"`
	Scope    string   `json:"scope,omitempty"`
	Ws       string   `json:"ws,omitempty"`
}

type ruleVector struct {
	In ruleDraft `json:"in"`
	// Error is the message of the refusal; the rest is the stored form.
	Error string  `json:"error,omitempty"`
	Port  int     `json:"port,omitempty"`
	Env   string  `json:"env,omitempty"`
	Mode  SSLMode `json:"mode,omitempty"`
	CA    string  `json:"ca,omitempty"`
}

// draw picks numbers that are the same on every run.
type draw struct {
	state [sha256.Size]byte
	used  int
	// odd is how rarely often leaves its first choice: once in odd times.
	odd int
}

func newDraw(seed string, odd int) *draw {
	return &draw{state: sha256.Sum256([]byte(seed)), odd: odd}
}

func (d *draw) below(limit int) int {
	if d.used == len(d.state) {
		d.state, d.used = sha256.Sum256(d.state[:]), 0
	}
	d.used += 2
	return (int(d.state[d.used-2])<<8 | int(d.state[d.used-1])) % limit
}

func (d *draw) of(choices []string) string { return choices[d.below(len(choices))] }

// often mostly gives the first choice, the good one.
func (d *draw) often(choices ...string) string {
	if d.below(d.odd) != 0 {
		return choices[0]
	}
	return d.of(choices)
}

func (d *draw) join(atoms []string, most int) string {
	var b strings.Builder
	for range d.below(most) {
		b.WriteString(d.of(atoms))
	}
	return b.String()
}

// urlTestStrings are the URLs written in url_test.go.
func urlTestStrings(t *testing.T) []string {
	t.Helper()
	parsed, err := goparser.ParseFile(gotoken.NewFileSet(), "url_test.go", nil, 0)
	if err != nil {
		t.Fatalf("parse url_test.go: %v", err)
	}
	var out []string
	ast.Inspect(parsed, func(n ast.Node) bool {
		if lit, ok := n.(*ast.BasicLit); ok && lit.Kind == gotoken.STRING {
			if s, err := strconv.Unquote(lit.Value); err == nil && strings.Contains(s, ":") {
				out = append(out, s)
			}
		}
		return true
	})
	return out
}

func urlCorpus(t *testing.T) []string {
	t.Helper()
	out := urlTestStrings(t)
	d := newDraw("FUG-672 url", 4)
	for range 1500 {
		scheme := d.often(string(EnginePostgres), "postgresql", "mysql", "mariadb", "MySQL", "jdbc:postgresql", "JDBC:mysql", "http", "", "1x")
		user := d.often("app", "", "a%40b", "a%00", "a b", "%ff", "é", "u[") + d.often("", ":hunter2", ":", ":p%40ss", ":p@ss", ":%zz", ":p+w", ":%ff")
		if d.below(3) != 0 {
			user += "@"
		}
		host := d.often("db.example", "localhost", "127.0.0.1", "[::1]", "[fe80::1%25eth0]", "[1.2.3.4]", "-h", "h_1", "a%20b", "", "h!", "[::ffff:127.0.0.1]")
		port := d.often("", ":5433", ":0", ":65535", ":65536", ":00080", ":x", ":", ":99999999999999999999")
		path := d.often("/shop", "", "/", "/a/b", "/a%2Fb", "/%ff", "/s%20p", "//x")
		query := make([]string, 0, 3)
		for range d.below(4) {
			name := d.often("sslmode", "ssl-mode", "sslMode", "user", string(kindPassword), "useSSL", "ssl", "sslrootcert", "sslCA", "sslcert", "sslkey", "sslCert", "other", "ss%6cmode", "%zz")
			value := d.often("require", "disable", "DISABLED", "verify-ca", "verify_identity", "verify-full", "prefer", "", "true", "false", "FALSE", "/tmp/ca.pem", "p%26q", "a+b", "%zz", "x;y", "İ")
			query = append(query, name+"="+value)
		}
		raw := scheme + "://" + user + host + port + path
		if len(query) > 0 {
			raw += "?" + strings.Join(query, "&")
		}
		out = append(out, raw+d.often("", "#frag", "#%zz", "?", "\n", " "))
	}
	atoms := []string{string(EnginePostgres), "jdbc:", ":", "//", "/", "?", "#", "@", "[", "]", "%", "25", "40", "ff", "&", "=", ";", " ", "+", ".", "a", "1", "\x7f", "é", string(kindPassword)}
	for range 1500 {
		out = append(out, d.often("postgres://", "mysql://", "")+d.join(atoms, 16))
	}
	return out
}

func urlVectorOf(raw string) urlVector {
	f, err := parseURL(raw)
	c := f.conn
	texts := []string{c.Host, c.Database, c.User, c.SSL.CAPath, c.SSL.CertPath, c.SSL.KeyPath}
	refused := err != nil
	for _, text := range texts {
		refused = refused || !utf8.ValidString(text)
	}
	if refused {
		return urlVector{URL: raw, Refused: true}
	}
	return urlVector{
		URL: raw, Engine: c.Engine, Host: c.Host, Port: c.Port, Database: c.Database, User: c.User, Password: []byte(f.password),
		Mode: c.SSL.Mode, CA: c.SSL.CAPath, Cert: c.SSL.CertPath, Key: c.SSL.KeyPath,
	}
}

func ruleCorpus() []ruleDraft {
	d := newDraw("FUG-672 rules", 16)
	long := func(n int) string { return strings.Repeat("n", n) }
	out := make([]ruleDraft, 1500)
	for i := range out {
		r := ruleDraft{
			Name:     d.often("shop", "", " shop", "shop ", "a\u00a0", "a\u2028", "a\u202e", "a\tb", "a\u00adb", "é", long(100), long(101)),
			Engine:   Engine(d.often(string(EnginePostgres), "mysql", "", "sqlite")),
			Host:     d.often("db.example", "localhost", "LocalHost", "127.0.0.1", "127.9.9.9", "::1", "::ffff:127.0.0.1", "::", "10.0.0.1", "-h", "h h", "h:1", "fe80::1%eth0", "é", "", long(253), long(254), "0127.0.0.1"),
			User:     d.often("app", "", long(128), long(129), "a\nb", "a\u200bb", "é"),
			Database: d.often("", "shop", long(129), "a\x00b"),
			Auth:     Auth(d.often("user_password", "none", "")),
			SaveMode: SaveMode(d.often("FOREVER", "UNTIL_RESTART", "NEVER", "")),
			Mode:     SSLMode(d.often("", "disable", "require", "verify-ca", "verify-full", "9")),
			CA:       d.often("", "/ca.pem", "~/ca.pem", "ca.pem", "~ca", "/a\u202eb", "/"+long(4096)),
			Cert:     d.often("", "/c.pem", "c.pem"),
			Key:      d.often("", "/k.pem", "k.pem"),
			Env:      d.often("dev", "", " PROD ", "Stg", "qa-1.x_y", "a b", "é", "DEV\u0130", "\u212a", long(32), long(33)),
			Color:    d.often("", "#a1B2c3", "#fff", "a1b2c3", "#gggggg", "#é1234"),
			Comment:  d.often("", "line\n\ttab", "a\rb", "a\u2066b", long(1000), long(1001)),
			Scope:    d.often("global", "workspace", "", "other"),
			Ws:       d.often("", "w1", long(129), "a\nb"),
		}
		r.Port = []int{0, 5432, 1, 65535, 0, 5432, 0, 65536}[d.below(8)]
		drawLists(d, &r)
		if r.Scope == "workspace" && d.below(4) != 0 {
			r.Ws = "w1"
		}
		out[i] = r
	}
	return out
}

// drawLists adds the schema filter and the column patterns, now and then too many of one.
func drawLists(d *draw, r *ruleDraft) {
	long := func(n int) string { return strings.Repeat("n", n) }
	for range d.below(3) {
		r.Filter = append(r.Filter, d.often("public", "", "a\nb", long(512), long(513)))
		r.Columns = append(r.Columns, d.often("*.password", "", "a\u200fb", long(513)))
	}
	if d.below(40) == 0 {
		for range 65 {
			r.Filter = append(r.Filter, "s")
		}
	}
	if d.below(40) == 0 {
		for range 257 {
			r.Columns = append(r.Columns, "c")
		}
	}
}

func ruleVectorOf(r *ruleDraft) (ruleVector, error) {
	c := Connection{
		Name: r.Name, Engine: r.Engine, Host: r.Host, Port: r.Port, Database: r.Database, User: r.User, Auth: r.Auth,
		SaveMode: r.SaveMode, SSL: SSL{Mode: r.Mode, CAPath: r.CA, CertPath: r.Cert, KeyPath: r.Key},
		EnvLabel: r.Env, Color: r.Color, Comment: r.Comment, SchemaFilter: r.Filter, SensitiveColumns: r.Columns,
		Scope: Scope{Kind: ScopeKind(r.Scope), WorkspaceID: r.Ws},
	}
	if err := normalize(&c); err != nil {
		var coded *errcode.Error
		if !errors.As(err, &coded) || coded.Code() != errcode.DatabaseInvalidConnection {
			return ruleVector{}, err
		}
		return ruleVector{In: *r, Error: coded.Message()}, nil
	}
	return ruleVector{In: *r, Port: c.Port, Env: c.EnvLabel, Mode: c.SSL.Mode, CA: c.SSL.CAPath}, nil
}

func checkVectors[T any](t *testing.T, path string, vectors []T) {
	t.Helper()
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	buf.WriteString("[\n")
	for i := range vectors {
		if i > 0 {
			buf.WriteString(",")
		}
		if err := enc.Encode(vectors[i]); err != nil {
			t.Fatalf("encode: %v", err)
		}
	}
	buf.WriteString("]\n")
	if flag.Lookup("update-database-parity").Value.String() == "true" {
		if err := os.WriteFile(path, buf.Bytes(), 0o600); err != nil {
			t.Fatalf("write: %v", err)
		}
	}
	current, err := os.ReadFile(filepath.Clean(path))
	if err != nil {
		t.Fatalf("read: %v", err)
	}
	if !bytes.Equal(current, buf.Bytes()) {
		t.Fatalf("%s is stale: run this test with -update-database-parity", path)
	}
}

func TestRustURLVectorsAreCurrent(t *testing.T) {
	t.Parallel()
	var out []urlVector
	for _, raw := range urlCorpus(t) {
		// The port cannot be given a request that is not UTF-8.
		if utf8.ValidString(raw) {
			out = append(out, urlVectorOf(raw))
		}
	}
	checkVectors(t, urlVectorsFile, out)
}

func TestRustRuleVectorsAreCurrent(t *testing.T) {
	t.Parallel()
	drafts := ruleCorpus()
	out := make([]ruleVector, len(drafts))
	for i := range drafts {
		v, err := ruleVectorOf(&drafts[i])
		if err != nil {
			t.Fatalf("normalize: %v", err)
		}
		out[i] = v
	}
	checkVectors(t, ruleVectorsFile, out)
}

// rowsVectorFile holds a connection and a history entry as this module sealed
// them under the cheap test keyring. Both ports must read them; sealing is
// random, so the file is written once and then read, not compared.
const rowsVectorFile = "../../core/crates/database/testdata/rows.json"

type connectionRow struct {
	ID          string `json:"id"`
	ScopeKind   string `json:"scope_kind"`
	ScopeID     string `json:"scope_id"`
	Name        string `json:"name"`
	SSHConfigID string `json:"ssh_config_id"`
	KeyID       string `json:"key_id"`
	Sealed      []byte `json:"sealed_body"`
	CreatedAt   int64  `json:"created_at"`
	UpdatedAt   int64  `json:"updated_at"`
}

type historyRow struct {
	ID           string `json:"id"`
	ConnectionID string `json:"connection_id"`
	StartedAt    int64  `json:"started_at"`
	KeyID        string `json:"key_id"`
	Sealed       []byte `json:"sealed_body"`
}

type rowsVector struct {
	Connection connectionRow `json:"connection"`
	History    historyRow    `json:"history"`
}

const (
	vectorName      = "from go"
	vectorStatement = "SELECT 1 -- from go"
)

func writeRowsVector(t *testing.T) {
	t.Helper()
	f := newFixture(t)
	saved, err := f.svc.Save(t.Context(), &SaveInput{Config: Connection{
		Name: vectorName, Engine: EnginePostgres, Host: "db.example", User: "app", Auth: AuthUserPassword,
		SaveMode: SaveNever, SSHConfigID: testSSHGlobal, EnvLabel: "qa", SensitiveColumns: []string{"*.token"},
		Scope: Scope{Kind: ScopeGlobal},
	}})
	if err != nil {
		t.Fatalf("Save: %v", err)
	}
	f.svc.record(t.Context(), &saved, vectorStatement, f.clk.Now(), 12*time.Millisecond, 3, nil, SourceAgent)
	var v rowsVector
	c, h := &v.Connection, &v.History
	err = f.db.QueryRowContext(t.Context(), `SELECT connection_id, scope_kind, scope_id, name, ssh_config_id, key_id, sealed_body, created_at, updated_at FROM database_connections`).
		Scan(&c.ID, &c.ScopeKind, &c.ScopeID, &c.Name, &c.SSHConfigID, &c.KeyID, &c.Sealed, &c.CreatedAt, &c.UpdatedAt)
	if err != nil {
		t.Fatalf("read the connection row: %v", err)
	}
	err = f.db.QueryRowContext(t.Context(), `SELECT history_id, connection_id, started_at, key_id, sealed_body FROM database_history`).
		Scan(&h.ID, &h.ConnectionID, &h.StartedAt, &h.KeyID, &h.Sealed)
	if err != nil {
		t.Fatalf("read the history row: %v", err)
	}
	raw, err := json.MarshalIndent(v, "", " ")
	if err != nil {
		t.Fatalf("encode: %v", err)
	}
	if err := os.WriteFile(rowsVectorFile, append(raw, '\n'), 0o600); err != nil {
		t.Fatalf("write: %v", err)
	}
}

// insertRows puts the vector's rows into the fixture's database, as they are.
func insertRows(t *testing.T, f *fixture, v *rowsVector) {
	t.Helper()
	c, h := &v.Connection, &v.History
	if _, err := f.db.ExecContext(t.Context(), `INSERT INTO database_connections (connection_id, scope_kind, scope_id, name, ssh_config_id, key_id, sealed_body, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		c.ID, c.ScopeKind, c.ScopeID, c.Name, c.SSHConfigID, c.KeyID, c.Sealed, c.CreatedAt, c.UpdatedAt); err != nil {
		t.Fatalf("insert the connection: %v", err)
	}
	if _, err := f.db.ExecContext(t.Context(), `INSERT INTO database_history (history_id, connection_id, started_at, key_id, sealed_body) VALUES (?, ?, ?, ?, ?)`,
		h.ID, h.ConnectionID, h.StartedAt, h.KeyID, h.Sealed); err != nil {
		t.Fatalf("insert the entry: %v", err)
	}
}

func readRowsVector(t *testing.T) rowsVector {
	t.Helper()
	raw, err := os.ReadFile(filepath.Clean(rowsVectorFile))
	if err != nil {
		t.Fatalf("read: %v", err)
	}
	var v rowsVector
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatalf("decode: %v", err)
	}
	return v
}

func TestRustRowVectorsAreReadHere(t *testing.T) {
	t.Parallel()
	if flag.Lookup("update-database-parity").Value.String() == "true" {
		writeRowsVector(t)
	}
	v := readRowsVector(t)
	f := newFixture(t)
	insertRows(t, f, &v)
	id := v.Connection.ID
	got, err := f.svc.Get(t.Context(), id, "")
	if err != nil || got.Name != vectorName || got.SSHConfigID != testSSHGlobal || got.EnvLabel != "qa" {
		t.Fatalf("Get = %v, %v", got.Name, err)
	}
	entries, err := f.svc.ListHistory(t.Context(), id, "", "", 0)
	if err != nil || len(entries) != 1 {
		t.Fatalf("ListHistory = %d entries, %v", len(entries), err)
	}
	if entry := &entries[0]; entry.SQL != vectorStatement || entry.Source != SourceAgent || entry.Rows != 3 {
		t.Fatalf("the entry is %+v", *entry)
	}
}
