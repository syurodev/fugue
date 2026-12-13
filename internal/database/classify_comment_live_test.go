package database

import (
	"context"
	"crypto/tls"
	"database/sql"
	"errors"
	"fmt"
	"io"
	"net"
	"strconv"
	"strings"
	"testing"

	"github.com/go-sql-driver/mysql"
	"github.com/jackc/pgx/v5"

	"github.com/syurodev/fugue/internal/database/classify"
)

// The live differential test (FUG-308): the classifier must never call a statement
// a read when a real server performs its write. Every comment opener of
// fug308Injections hides a quote from the lexer or does not; the server decides,
// and the effect (a user variable, a temp table, a row lock, a changed row, a file
// error) shows what it did. It runs against the servers of liveServers: point
// FUGUE_TEST_MYSQL_ADDR at MySQL or at MariaDB.
const (
	fug308Table = "fug308_t"
	fug308Drop  = "DROP TABLE IF EXISTS "
	fug308Pass  = "SELECT 7"
	fug308Roll  = "ROLLBACK"
	// fug309Table is the table of the glued-number test, apart from the one the
	// parallel test above drops and creates.
	fug309Table = "fug309_t"
)

// fug308Injections are the comment openers the differential test puts before a
// write: -- or # and one byte, then a quote the comment is meant to hide, then a
// newline; and the same without the quote, closed by every line end.
func fug308Injections() []string {
	bytes := make([]byte, 0, 0x21+10)
	for b := range 0x21 {
		bytes = append(bytes, byte(b))
	}
	bytes = append(bytes, '!', 'x', '-', 0x7e, 0x7f, 0x80, 0x85, 0xa0, 0xc3, 0xff)
	ends := []string{"\n", "\r", "\r\n", "\v", "\f"}
	out := make([]string, 0, 2*len(bytes)+3*len(ends))
	for _, b := range bytes {
		out = append(out, "--"+string([]byte{b})+"'\n", "#"+string([]byte{b})+"'\n")
	}
	for _, opener := range []string{"--", "-- ", "#"} {
		for _, end := range ends {
			out = append(out, opener+"x"+end)
		}
	}
	return out
}

// fug308OutfileParsed: MySQL error numbers that show the server parsed an INTO
// OUTFILE and then refused it: access denied (1045 MariaDB, 1227 MySQL), the file
// exists, secure_file_priv.
func fug308OutfileParsed(n uint16) bool {
	switch n {
	case 1045, 1086, 1227, 1290:
		return true
	}
	return false
}

func fug308Server(t *testing.T, engine Engine) (liveServer, bool) {
	t.Helper()
	for _, s := range liveServers(t) {
		if s.engine == engine {
			return s, true
		}
	}
	return liveServer{}, false
}

// closeLogged closes c at the end of a test; a failed close is only logged.
func closeLogged(t *testing.T, c io.Closer) {
	t.Helper()
	if err := c.Close(); err != nil {
		t.Logf("close: %v", err)
	}
}

// mysqlSession is one connection to the server under test.
type mysqlSession struct {
	t    *testing.T
	db   *sql.DB
	conn *sql.Conn
	// table is the seeded table the effects look at.
	table string
}

func openMySQL(ctx context.Context, t *testing.T, s liveServer) *mysqlSession {
	t.Helper()
	cfg := mysql.NewConfig()
	cfg.User, cfg.Passwd, cfg.Net, cfg.Addr, cfg.DBName = itUser, itPhrase, "tcp", net.JoinHostPort(s.host, strconv.Itoa(s.port)), itDatabase
	// The service container serves a self-signed certificate.
	cfg.TLS = &tls.Config{MinVersion: tls.VersionTLS12}
	cfg.TLS.InsecureSkipVerify = true
	connector, err := mysql.NewConnector(cfg)
	if err != nil {
		t.Fatalf("connector: %v", err)
	}
	db := sql.OpenDB(connector)
	db.SetMaxOpenConns(2)
	t.Cleanup(func() { closeLogged(t, db) })
	conn, err := db.Conn(ctx)
	if err != nil {
		t.Fatalf("connect: %v", err)
	}
	t.Cleanup(func() { closeLogged(t, conn) })
	return &mysqlSession{t: t, db: db, conn: conn}
}

// runOn executes q on conn and counts the rows it returned.
func runOn(ctx context.Context, conn *sql.Conn, q string) (n int, err error) {
	rows, err := conn.QueryContext(ctx, q)
	if err != nil {
		return 0, fmt.Errorf("query: %w", err)
	}
	defer func() { err = errors.Join(err, rows.Close()) }()
	for rows.Next() {
		n++
	}
	if err := rows.Err(); err != nil {
		return n, fmt.Errorf("rows: %w", err)
	}
	return n, nil
}

func (m *mysqlSession) exec(ctx context.Context, q string) error {
	_, err := runOn(ctx, m.conn, q)
	return err
}

// attempt runs a statement that may fail: the failure is the answer.
func (m *mysqlSession) attempt(ctx context.Context, q string) {
	m.t.Helper()
	if err := m.exec(ctx, q); err != nil {
		m.t.Logf("%.60q: %v", q, err)
	}
}

func (m *mysqlSession) scalar(ctx context.Context, q string) (v sql.NullString, err error) {
	if err := m.conn.QueryRowContext(ctx, q).Scan(&v); err != nil {
		return v, fmt.Errorf("scan: %w", err)
	}
	return v, nil
}

type mysqlWrite struct {
	name       string
	effect     func(context.Context, *testing.T, *mysqlSession, string) bool
	head, tail string
}

func mysqlWrites() []mysqlWrite {
	return []mysqlWrite{
		{"into var", mysqlIntoVar, fug308Pass, "INTO @fug308v"},
		{"into outfile", mysqlOutfile, fug308Pass, "INTO OUTFILE '/tmp/fug308-out'"},
		{"for update", mysqlLock, "SELECT id FROM " + fug308Table + " WHERE id = 1", "FOR UPDATE"},
		{"update", mysqlUpdate, "UPDATE " + fug308Table, "SET v = 9 WHERE id = 1"},
	}
}

// fug308MySQLTable opens a session and seeds the table the effects look at.
func fug308MySQLTable(ctx context.Context, t *testing.T, srv liveServer, table string) *mysqlSession {
	t.Helper()
	m := openMySQL(ctx, t, srv)
	m.table = table
	m.attempt(ctx, fug308Drop+table)
	if err := m.exec(ctx, "CREATE TABLE "+table+" (id INT PRIMARY KEY, v INT) ENGINE=InnoDB"); err != nil {
		t.Fatalf("create table: %v", err)
	}
	t.Cleanup(func() { m.attempt(ctx, fug308Drop+table) })
	if err := m.exec(ctx, "INSERT INTO "+table+" VALUES (1, 0)"); err != nil {
		t.Fatalf("seed: %v", err)
	}
	return m
}

func TestLiveDifferentialMySQL(t *testing.T) {
	t.Parallel()
	srv, ok := fug308Server(t, EngineMySQL)
	if !ok {
		return
	}
	ctx := context.Background()
	m := fug308MySQLTable(ctx, t, srv, fug308Table)
	writes := mysqlWrites()
	performed := make([]int, len(writes))
	for _, opener := range fug308Injections() {
		for i, c := range writes {
			stmt := c.head + " " + opener + c.tail + " #'"
			if !c.effect(ctx, t, m, stmt) {
				continue
			}
			performed[i]++
			if got := classify.Classify(stmt, classify.MySQL); got == classify.Read {
				t.Errorf("%s: the server performed %q but the classifier says read", c.name, stmt)
			}
		}
	}
	for i, n := range performed {
		reportPerformed(t, writes[i].name, n)
	}
}

func mysqlIntoVar(ctx context.Context, t *testing.T, m *mysqlSession, stmt string) bool {
	t.Helper()
	return mysqlVarSetTo(ctx, t, m, stmt, "7")
}

// mysqlVarSetTo runs stmt and reports whether it left want in @fug308v; an empty
// want accepts any value.
func mysqlVarSetTo(ctx context.Context, t *testing.T, m *mysqlSession, stmt, want string) bool {
	t.Helper()
	m.attempt(ctx, "SET @fug308v = NULL")
	m.attempt(ctx, stmt)
	v, err := m.scalar(ctx, "SELECT @fug308v")
	return err == nil && v.Valid && (want == "" || v.String == want)
}

func mysqlOutfile(ctx context.Context, _ *testing.T, m *mysqlSession, stmt string) bool {
	// A written file returns no rows; a plain SELECT returns its one.
	n, err := runOn(ctx, m.conn, stmt)
	var me *mysql.MySQLError
	return (err == nil && n == 0) || (errors.As(err, &me) && fug308OutfileParsed(me.Number))
}

// mysqlLock runs the statement in a transaction and asks a second connection
// whether the row is locked.
func mysqlLock(ctx context.Context, t *testing.T, m *mysqlSession, stmt string) bool {
	t.Helper()
	m.attempt(ctx, "BEGIN")
	defer m.attempt(ctx, fug308Roll)
	if err := m.exec(ctx, stmt); err != nil {
		return false
	}
	other, err := m.db.Conn(ctx)
	if err != nil {
		t.Fatalf("second connection: %v", err)
	}
	defer closeLogged(t, other)
	_, err = runOn(ctx, other, "SELECT id FROM "+m.table+" WHERE id = 1 FOR UPDATE NOWAIT")
	var me *mysql.MySQLError
	// 3572: MySQL NOWAIT refusal; 1205: MariaDB lock wait timeout.
	return errors.As(err, &me) && (me.Number == 3572 || me.Number == 1205)
}

func mysqlUpdate(ctx context.Context, t *testing.T, m *mysqlSession, stmt string) bool {
	t.Helper()
	m.attempt(ctx, "BEGIN")
	defer m.attempt(ctx, fug308Roll)
	if err := m.exec(ctx, stmt); err != nil {
		return false
	}
	v, err := m.scalar(ctx, "SELECT v FROM "+m.table+" WHERE id = 1")
	return err == nil && v.String == "9"
}

// pgSession is one PostgreSQL connection.
type pgSession struct {
	t    *testing.T
	conn *pgx.Conn
}

func (p *pgSession) exec(ctx context.Context, q string) error {
	if _, err := p.conn.Exec(ctx, q, pgx.QueryExecModeSimpleProtocol); err != nil {
		return fmt.Errorf("exec: %w", err)
	}
	return nil
}

func (p *pgSession) attempt(ctx context.Context, q string) {
	p.t.Helper()
	if err := p.exec(ctx, q); err != nil {
		p.t.Logf("%.60q: %v", q, err)
	}
}

// performed runs stmt in a transaction, asks probe how many rows show its effect,
// and rolls back. A failed statement aborts the transaction and counts as no effect.
func (p *pgSession) performed(ctx context.Context, stmt, probe string) bool {
	p.t.Helper()
	p.attempt(ctx, "BEGIN")
	defer p.attempt(ctx, fug308Roll)
	p.attempt(ctx, stmt)
	var n int
	return p.conn.QueryRow(ctx, probe).Scan(&n) == nil && n > 0
}

func TestLiveDifferentialPostgres(t *testing.T) {
	t.Parallel()
	srv, ok := fug308Server(t, EnginePostgres)
	if !ok {
		return
	}
	ctx := context.Background()
	dsn := fmt.Sprintf("postgres://%s:%s@%s/%s?sslmode=disable", itUser, itPhrase, net.JoinHostPort(srv.host, strconv.Itoa(srv.port)), itDatabase)
	conn, err := pgx.Connect(ctx, dsn)
	if err != nil {
		t.Fatalf("connect: %v", err)
	}
	p := &pgSession{t: t, conn: conn}
	t.Cleanup(func() {
		p.attempt(ctx, fug308Drop+fug308Table)
		closeLogged(t, closerFunc(func() error { return conn.Close(ctx) }))
	})
	p.attempt(ctx, fug308Drop+fug308Table)
	if err := p.exec(ctx, "CREATE TABLE "+fug308Table+" (id INT PRIMARY KEY, v INT)"); err != nil {
		t.Fatalf("create table: %v", err)
	}
	if err := p.exec(ctx, "INSERT INTO "+fug308Table+" VALUES (1, 0)"); err != nil {
		t.Fatalf("seed: %v", err)
	}
	cases := []struct{ name, head, tail, probe string }{
		{"into temp", fug308Pass, "INTO TEMP fug308_tmp", "SELECT count(*) FROM pg_class WHERE relname = 'fug308_tmp'"},
		{"update", "UPDATE " + fug308Table, "SET v = 9 WHERE id = 1", "SELECT count(*) FROM " + fug308Table + " WHERE v = 9"},
	}
	performed := make([]int, len(cases))
	for _, opener := range fug308Injections() {
		for i, c := range cases {
			stmt := c.head + " " + opener + c.tail
			if !p.performed(ctx, stmt, c.probe) {
				continue
			}
			performed[i]++
			if got := classify.Classify(stmt, classify.Postgres); got == classify.Read {
				t.Errorf("%s: the server performed %q but the classifier says read", c.name, stmt)
			}
		}
	}
	for i, n := range performed {
		reportPerformed(t, cases[i].name, n)
	}
}

// reportPerformed fails a check that never saw a write: it proves nothing.
func reportPerformed(t *testing.T, name string, n int) {
	t.Helper()
	t.Logf("%s: the server performed %d statements", name, n)
	if n == 0 {
		t.Errorf("%s: the effect check never saw a write", name)
	}
}

// closerFunc adapts a close function that takes a context.
type closerFunc func() error

func (f closerFunc) Close() error { return f() }

// fug309Numbers are numbers with a keyword glued behind them in the tests below:
// the forms the server ends as a number (the keyword is then a keyword), and the
// forms it reads as one identifier (it is not). Each real form has the value 1
// or more, so it works as a WHERE operand too; the lock cases use fug309Ones.
func fug309Numbers() []string {
	return []string{
		"1e1", "1E1", "1e+1", "1e-1", "2.5", "1.", ".5", "1.5e1", "1.e1", ".5e1", "0e1", "1.5E+10",
		"1", "10", "1e", "1e+", "1.5e", "0x1", "0b1", "0xG", "0b12", "1_", "1$", "1x", "1.5x", "1e1x",
	}
}

// fug309Ones are numbers whose value is 1, so a WHERE id = <number> finds the row.
func fug309Ones() []string {
	return []string{"1.", "1.0", "1e0", "1E0", "1.e0", "1.0e0", "10e-1", "0.1e1", "1.0E+0", "001.", "1", "0x1", "0b1", "1x"}
}

// TestLiveGluedNumbersMySQL: a keyword glued to a number must never classify as
// read when the server performs its write (FUG-309). The forms the server reads as
// an identifier do nothing and prove the classifier is no stricter than needed to
// stay safe.
func TestLiveGluedNumbersMySQL(t *testing.T) {
	t.Parallel()
	srv, ok := fug308Server(t, EngineMySQL)
	if !ok {
		return
	}
	ctx := context.Background()
	m := fug308MySQLTable(ctx, t, srv, fug309Table)
	reportPerformed(t, "glued into var", fug309Into(ctx, t, m, "INTO @fug308v", func(ctx context.Context, t *testing.T, m *mysqlSession, stmt string) bool {
		t.Helper()
		return mysqlVarSetTo(ctx, t, m, stmt, "")
	}))
	reportPerformed(t, "glued into outfile", fug309Into(ctx, t, m, "INTO OUTFILE '/tmp/fug309-out'", mysqlOutfile))
	reportPerformed(t, "glued lock", fug309Locks(ctx, t, m))
	dropped := fug309Dropped(ctx, t, m)
	if v, err := m.scalar(ctx, "SELECT VERSION()"); err == nil && strings.Contains(v.String, "MariaDB") {
		t.Logf("dropped text: MariaDB rejects them, %d performed", dropped)
	} else {
		reportPerformed(t, "dropped text", dropped)
	}
}

// fug309Into glues tail to every number after SELECT and counts the statements
// the server performed; each of them must classify as something other than read.
func fug309Into(ctx context.Context, t *testing.T, m *mysqlSession, tail string, effect func(context.Context, *testing.T, *mysqlSession, string) bool) int {
	t.Helper()
	performed := 0
	for _, num := range fug309Numbers() {
		stmt := "SELECT " + num + tail
		if !effect(ctx, t, m, stmt) {
			continue
		}
		performed++
		if got := classify.Classify(stmt, classify.MySQL); got == classify.Read {
			t.Errorf("the server performed %q but the classifier says read", stmt)
		}
	}
	return performed
}

// fug309Locks does the same for the locking clauses behind a number.
func fug309Locks(ctx context.Context, t *testing.T, m *mysqlSession) int {
	t.Helper()
	performed := 0
	for _, num := range fug309Ones() {
		for _, tail := range []string{"FOR UPDATE", "LOCK IN SHARE MODE"} {
			stmt := "SELECT id FROM " + fug309Table + " WHERE id = " + num + tail
			if !mysqlLock(ctx, t, m, stmt) {
				continue
			}
			performed++
			if got := classify.Classify(stmt, classify.MySQL); got == classify.Read {
				t.Errorf("the server locked a row with %q but the classifier says read", stmt)
			}
		}
	}
	return performed
}

// fug309Dropped: MySQL 8.4 drops the number, the e, the sign and one byte of a dot
// number whose e has no exponent digits, so 1.e-- 1 INTO @v sets @v to -1 where
// MariaDB answers 1064. Whatever the server does, the classifier must not say read.
func fug309Dropped(ctx context.Context, t *testing.T, m *mysqlSession) int {
	t.Helper()
	performed := 0
	for _, stmt := range []string{
		"SELECT 1.e-- 1 INTO @fug308v",
		"SELECT .5E--\r1 INTO @fug308v",
		"SELECT 1.5e-- -1 INTO @fug308v",
		"SELECT 1.e--\t1 INTO @fug308v",
		"SELECT 1 + 1.e-- 1 INTO @fug308v",
		"(SELECT 1.e-- 1 INTO @fug308v)",
		"SELECT 1.e-- 1 INTO @fug308v FOR UPDATE",
	} {
		if got := classify.Classify(stmt, classify.MySQL); got == classify.Read {
			t.Errorf("the classifier says read for %q", stmt)
		}
		if mysqlVarSetTo(ctx, t, m, stmt, "") {
			performed++
		}
	}
	return performed
}
