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

func TestLiveDifferentialMySQL(t *testing.T) {
	t.Parallel()
	srv, ok := fug308Server(t, EngineMySQL)
	if !ok {
		return
	}
	ctx := context.Background()
	m := openMySQL(ctx, t, srv)
	m.attempt(ctx, fug308Drop+fug308Table)
	if err := m.exec(ctx, "CREATE TABLE "+fug308Table+" (id INT PRIMARY KEY, v INT) ENGINE=InnoDB"); err != nil {
		t.Fatalf("create table: %v", err)
	}
	t.Cleanup(func() { m.attempt(ctx, fug308Drop+fug308Table) })
	if err := m.exec(ctx, "INSERT INTO "+fug308Table+" VALUES (1, 0)"); err != nil {
		t.Fatalf("seed: %v", err)
	}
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
	m.attempt(ctx, "SET @fug308v = NULL")
	m.attempt(ctx, stmt)
	v, err := m.scalar(ctx, "SELECT @fug308v")
	return err == nil && v.Valid && v.String == "7"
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
	_, err = runOn(ctx, other, "SELECT id FROM "+fug308Table+" WHERE id = 1 FOR UPDATE NOWAIT")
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
	v, err := m.scalar(ctx, "SELECT v FROM "+fug308Table+" WHERE id = 1")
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
