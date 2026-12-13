package database

import (
	"context"
	"database/sql"
	"database/sql/driver"
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"sync/atomic"
	"time"

	"github.com/go-sql-driver/mysql"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	myKillTimeout = 10 * time.Second
	// myErrInterrupted and myErrKilled are the errors of a statement stopped by
	// KILL QUERY; myErrTimeLimit is the one cut by MySQL's max_execution_time and
	// myErrMariaTimeLimit the one cut by MariaDB's max_statement_time.
	myErrInterrupted    = 1317
	myErrKilled         = 1927
	myErrTimeLimit      = 3024
	myErrMariaTimeLimit = 1969
)

// OpenConn opens the connection of a session on a one-connection pool of its
// own, so that the session holds the limiter of its connection (my_limit.go):
// under TLS it resets the count at every row. The pool dies with the session
// (Discard). The handle's pool serves the side connection of a KILL.
func (h *myHandle) OpenConn(ctx context.Context) (Conn, error) {
	var lim atomic.Pointer[limitedConn]
	connector, err := mysql.NewConnector(mysqlConfig(h.spec, func(lc *limitedConn) {
		if h.spec.TLS != nil {
			lc.perRow()
		}
		lim.Store(lc)
	}))
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "build mysql configuration", err)
	}
	own := sql.OpenDB(connector)
	own.SetMaxOpenConns(1)
	own.SetMaxIdleConns(1)
	c, err := own.Conn(ctx)
	if err != nil {
		closeQuietly(own)
		return nil, classifyMy(err, h.spec)
	}
	link := &myLink{c: c, own: own, lim: &lim, db: h.db, spec: h.spec}
	if err := link.identify(ctx); err != nil {
		link.Discard(ctx)
		return nil, classifyMy(err, h.spec)
	}
	return link, nil
}

// identify reads the thread id and the identity of the server the connection is on.
func (c *myLink) identify(ctx context.Context) error {
	if err := c.c.QueryRowContext(ctx, "SELECT CONNECTION_ID()").Scan(&c.id); err != nil {
		return fmt.Errorf("read the connection id: %w", err)
	}
	var err error
	if c.ident, c.mariadb, err = serverIdent(ctx, c.c); err != nil {
		return err
	}
	return c.Refresh(ctx)
}

// Refresh reads @@character_set_client and @@sql_mode from the session and caches
// them for Trusted.
func (c *myLink) Refresh(ctx context.Context) error {
	var err error
	c.state, err = loadMySQLState(ctx, c)
	return err
}

// loadMySQLState reads the state; a failed read leaves nothing known, so nothing
// is trusted until a read succeeds.
func loadMySQLState(ctx context.Context, conn Conn) (mySQLState, error) {
	st, err := readMySQLState(ctx, conn)
	if err != nil {
		return mySQLState{}, err
	}
	return st, nil
}

// Trusted is true while the session's client character set is UTF-8 (as of the
// last Refresh).
func (c *myLink) Trusted() bool { return c.state.trusted() }

// rowQuerier is a *sql.Conn or a *sql.DB.
type rowQuerier interface {
	QueryRowContext(ctx context.Context, query string, args ...any) *sql.Row
}

// serverIdent names the server a connection is on, so that a KILL goes only to
// the server that holds the statement: @@server_uuid on MySQL, server id and
// host name on MariaDB, which has no UUID. A pool behind a proxy or a failover can
// hand out a connection to another server than the one the session runs on.
func serverIdent(ctx context.Context, q rowQuerier) (ident string, mariadb bool, err error) {
	var version string
	if err = q.QueryRowContext(ctx, "SELECT VERSION()").Scan(&version); err != nil {
		return "", false, fmt.Errorf("read the server version: %w", err)
	}
	mariadb = strings.Contains(version, "MariaDB")
	query := "SELECT @@server_uuid"
	if mariadb {
		query = "SELECT CONCAT(@@server_id, '/', @@hostname)"
	}
	if err = q.QueryRowContext(ctx, query).Scan(&ident); err != nil {
		return "", false, fmt.Errorf("read the server identity: %w", err)
	}
	return ident, mariadb, nil
}

// discardSQLConn closes a connection and makes the pool drop it instead of
// reusing it, so SET, temp tables and transactions end with it.
func discardSQLConn(c *sql.Conn) {
	if err := c.Raw(func(any) error { return driver.ErrBadConn }); err != nil && !errors.Is(err, driver.ErrBadConn) {
		return
	}
	if err := c.Close(); err != nil {
		return
	}
}

type myLink struct {
	c *sql.Conn
	// own is the pool the connection came from: one connection, closed with the
	// session. lim is the limiter of that connection.
	own  *sql.DB
	lim  *atomic.Pointer[limitedConn]
	db   *sql.DB
	spec *Spec
	id   uint64
	// ident names the server the session's connection is on; mariadb says it is
	// MariaDB.
	ident   string
	mariadb bool
	// tx is inferred from the statements: the driver does not expose the
	// server's status flags. autocommit0 and inTx are read from the server after
	// each statement (inTx only exists on MariaDB).
	tx, autocommit0, inTx bool
	// state is the session's character set and sql_mode as of the last Refresh.
	state mySQLState
}

func (c *myLink) Query(ctx context.Context, query string) (RowSet, error) {
	rows, err := c.c.QueryContext(ctx, query)
	if err != nil {
		return nil, myQueryError(err, c.spec)
	}
	rs := &myRows{c: c, rows: rows, query: query}
	if err := rs.loadColumns(); err != nil {
		closeRows(rows)
		return nil, err
	}
	return rs, nil
}

// Cancel stops the running statement with KILL QUERY on a side connection. The
// session's connection stays open. Only when the kill cannot be sent does the
// statement's context end, which closes the connection.
func (c *myLink) Cancel(ctx context.Context, cancel context.CancelFunc) {
	kctx, done := context.WithTimeout(context.WithoutCancel(ctx), myKillTimeout)
	defer done()
	side, err := c.db.Conn(kctx)
	if err != nil {
		cancel()
		return
	}
	defer closeSQLConn(side)
	// The side connection may be on another server than the session's: a KILL
	// there would stop somebody else's statement with the same thread id.
	if ident, _, identErr := serverIdent(kctx, side); identErr != nil || ident != c.ident {
		cancel()
		return
	}
	if _, execErr := side.ExecContext(kctx, "KILL QUERY "+strconv.FormatUint(c.id, 10)); execErr != nil {
		cancel()
	}
}

func closeSQLConn(c *sql.Conn) {
	if err := c.Close(); err != nil {
		return
	}
}

func (c *myLink) AbortsTxOnCancel() bool { return false }

func (c *myLink) TxState() TxState {
	open := c.tx
	if c.mariadb {
		open = c.inTx
	}
	return TxState{Open: open || c.autocommit0}
}

// refreshTx reads autocommit (and MariaDB's in_transaction) after a statement: a
// session with autocommit off is in a transaction whatever the statements said.
func (c *myLink) refreshTx(ctx context.Context) {
	var autocommit, inTx int
	var err error
	if c.mariadb {
		err = c.c.QueryRowContext(ctx, "SELECT @@autocommit, @@in_transaction").Scan(&autocommit, &inTx)
	} else {
		err = c.c.QueryRowContext(ctx, "SELECT @@autocommit").Scan(&autocommit)
	}
	if err != nil {
		return // the inferred state stands
	}
	c.autocommit0, c.inTx = autocommit == 0, inTx == 1
}

func (c *myLink) Discard(context.Context) {
	discardSQLConn(c.c)
	closeQuietly(c.own)
}

// observe updates the inferred transaction state after a statement succeeded.
func (c *myLink) observe(query string) {
	stmts := classify.Split(query, classify.MySQL)
	if len(stmts) != 1 {
		return
	}
	st := stmts[0]
	words := strings.Fields(strings.ToUpper(st.Text))
	switch {
	case st.Verb == "BEGIN", st.Verb == "START" && len(words) > 1 && words[1] == "TRANSACTION":
		c.tx = true
	case st.Verb == "COMMIT", st.Verb == "ROLLBACK" && !containsWord(words, "TO"):
		c.tx = false
	case st.Verb == "SET" && containsWord(words, "AUTOCOMMIT"):
		c.tx = false
	case st.Kind == classify.DDL:
		c.tx = false // DDL commits implicitly
	}
}

func containsWord(words []string, w string) bool {
	for _, x := range words {
		if x == w || strings.HasPrefix(x, w+"=") {
			return true
		}
	}
	return false
}

type myRows struct {
	c      *myLink
	rows   *sql.Rows
	query  string
	cols   []ResultColumn
	failed bool
	done   bool
}

func (r *myRows) loadColumns() error {
	types, err := r.rows.ColumnTypes()
	if err != nil {
		return myQueryError(err, r.c.spec)
	}
	r.cols = make([]ResultColumn, len(types))
	for i, t := range types {
		r.cols[i] = ResultColumn{Name: cleanName(t.Name()), TypeName: cleanName(strings.ToLower(t.DatabaseTypeName()))}
		if nullable, ok := t.Nullable(); ok {
			r.cols[i].Nullable = &nullable
		}
	}
	return nil
}

func (r *myRows) Columns() []ResultColumn { return r.cols }

func (r *myRows) Next() bool {
	if r.done || len(r.cols) == 0 {
		return false
	}
	return r.step()
}

// step reads the next row. The bound under TLS is one row (my_limit.go), so the
// count restarts before each.
func (r *myRows) step() bool {
	if lc := r.c.lim.Load(); lc != nil {
		lc.resetRow()
	}
	return r.rows.Next()
}

// drain reads what is left of the statement and keeps none of it. The driver
// would do the same in rows.Close, but without going through step, so under TLS
// the whole rest would count as one row and a long result would kill the
// connection, and the transaction with it.
func (r *myRows) drain() {
	for r.step() {
	}
	for r.rows.NextResultSet() {
		for r.step() {
		}
	}
}

func (r *myRows) NextResultSet() bool {
	if r.done || !r.rows.NextResultSet() {
		return false
	}
	return r.loadColumns() == nil
}

func (r *myRows) Err() error {
	if err := r.rows.Err(); err != nil {
		r.failed = true
		return myQueryError(err, r.c.spec)
	}
	return nil
}

func (r *myRows) Scan(m ScanMode) ([]Value, error) {
	cells := make([]sql.RawBytes, len(r.cols))
	dest := make([]any, len(cells))
	for i := range cells {
		dest[i] = &cells[i]
	}
	if err := r.rows.Scan(dest...); err != nil {
		return nil, myQueryError(err, r.c.spec)
	}
	out := make([]Value, len(cells))
	for i, cell := range cells {
		if cell != nil {
			out[i] = myValue(r.cols[i].TypeName, cell, m)
		}
	}
	return out, nil
}

// Close finishes the statement. For one with no result set it asks the server
// what it did in one statement, the rows it changed and the count of warnings,
// because any later statement clears them. MariaDB then lists the warnings; MySQL
// 8 has cleared them by then, so only their count is reported.
func (r *myRows) Close(ctx context.Context) Done {
	if !r.done && !r.failed && len(r.cols) > 0 {
		r.drain()
		if r.rows.Err() != nil {
			r.failed = true
		}
	}
	r.done = true
	multi := len(r.cols) > 0
	closeRows(r.rows)
	var d Done
	if r.failed {
		return d
	}
	r.c.observe(r.query)
	qctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), myKillTimeout)
	defer cancel()
	// Any further statement resets what the server says about this one, so the
	// transaction state is read last.
	defer r.c.refreshTx(qctx)
	if multi {
		return d
	}
	var n, warnings int64
	if err := r.c.c.QueryRowContext(qctx, "SELECT ROW_COUNT(), @@warning_count").Scan(&n, &warnings); err != nil {
		return d
	}
	if n >= 0 {
		d.RowsAffected, d.HasRowsAffected = n, true
	}
	if warnings > 0 {
		d.Notices = r.c.warnings(qctx, warnings)
	}
	return d
}

// warnings lists the warnings of the last statement where the server still has
// them, and otherwise says how many there were.
func (c *myLink) warnings(ctx context.Context, count int64) []string {
	var list noticeList
	if rows, err := c.c.QueryContext(ctx, "SHOW WARNINGS"); err == nil {
		for rows.Next() {
			var level, code, msg string
			if rows.Scan(&level, &code, &msg) == nil {
				list.add(level + " " + code + ": " + msg)
			}
		}
		closeRows(rows)
	}
	if len(list.items) == 0 {
		list.add(strconv.FormatInt(count, 10) + " warning(s) reported by the server")
	}
	return list.items
}

// myValue encodes one non-null cell by the column's type name (DB-14). The text
// protocol gives every value as text.
func myValue(typeName string, raw []byte, m ScanMode) Value {
	name := strings.TrimPrefix(typeName, "unsigned ")
	switch name {
	case "tinyint", "smallint", "mediumint", "int", "bigint", "year":
		return intValue(raw, m)
	case "decimal":
		return textValue(KindDecimal, raw, m)
	case "float", "double":
		return textValue(KindFloat, raw, m)
	case "date":
		return textValue(KindDate, raw, m)
	case "time":
		return textValue(KindTime, raw, m)
	case "datetime", "timestamp":
		return textValue(KindTimestamp, raw, m)
	case "json":
		return textValue(KindJSON, raw, m)
	case "char", "varchar", "text", "tinytext", "mediumtext", "longtext":
		return textValue(KindText, raw, m)
	case "binary", "varbinary", "blob", "tinyblob", "mediumblob", "longblob", "bit", "geometry":
		return binaryValue(raw, m)
	}
	return textValue(KindOther, raw, m)
}

// myQueryError turns a driver failure into the coded error of a statement.
func myQueryError(err error, spec *Spec) error {
	var myErr *mysql.MySQLError
	if errors.As(err, &myErr) {
		code := errcode.DatabaseQueryFailed
		switch myErr.Number {
		case myErrInterrupted, myErrKilled:
			code = errcode.Canceled
		case myErrTimeLimit, myErrMariaTimeLimit:
			code = errcode.DatabaseTimeout
		}
		return newQueryError(code, string(myErr.SQLState[:]), myErr.Message, 0, spec)
	}
	return transportQueryError(err, spec)
}

// mySQLState is what the session reads of its own settings that change how the
// server parses the next statement.
type mySQLState struct {
	charset        string
	noBackslashEsc bool
	known          bool
}

// trusted: the client character set is UTF-8, so a byte the lexer takes for part
// of a character is one to the server too (a charset like latin1 or sjis can read
// it as white space or as a quote).
func (m mySQLState) trusted() bool {
	switch strings.ToLower(m.charset) {
	case "utf8mb4", "utf8mb3", "utf8":
		return m.known
	}
	return false
}

// readMySQLState reads the settings from the session itself with one query. It is
// the single reader of sql_mode (browse uses it for NO_BACKSLASH_ESCAPES) and of
// the client character set. No statement may be running on conn.
func readMySQLState(ctx context.Context, conn Conn) (mySQLState, error) {
	rs, err := conn.Query(ctx, "SELECT @@SESSION.character_set_client, @@SESSION.sql_mode")
	if err != nil {
		return mySQLState{}, errcode.Wrap(errcode.CodeOf(err), "read the session's character set and sql_mode", err)
	}
	var st mySQLState
	if rs.Next() {
		if vals, scanErr := rs.Scan(PageMode()); scanErr == nil && len(vals) == 2 {
			st.charset, st.known = vals[0].Text, true
			st.noBackslashEsc = slices.Contains(strings.Split(strings.ToUpper(vals[1].Text), ","), "NO_BACKSLASH_ESCAPES")
		}
	}
	rs.Close(ctx)
	return st, nil
}
