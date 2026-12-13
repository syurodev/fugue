package database

import (
	"context"
	"database/sql"
	"database/sql/driver"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/go-sql-driver/mysql"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	myKillTimeout = 10 * time.Second
	// myErrInterrupted and myErrKilled are the errors of a statement stopped by
	// KILL QUERY and of one cut by max_execution_time.
	myErrInterrupted = 1317
	myErrKilled      = 1927
	myErrTimeLimit   = 3024
)

// OpenConn takes one connection out of the pool for a session. The pool's limit
// leaves room beside the sessions for the side connection of a KILL.
func (h *myHandle) OpenConn(ctx context.Context) (Conn, error) {
	c, err := h.db.Conn(ctx)
	if err != nil {
		return nil, classifyMy(err, h.spec)
	}
	var id uint64
	if idErr := c.QueryRowContext(ctx, "SELECT CONNECTION_ID()").Scan(&id); idErr != nil {
		discardSQLConn(c)
		return nil, classifyMy(idErr, h.spec)
	}
	ident, mariadb, err := serverIdent(ctx, c)
	if err != nil {
		discardSQLConn(c)
		return nil, classifyMy(err, h.spec)
	}
	return &myLink{c: c, db: h.db, spec: h.spec, id: id, ident: ident, mariadb: mariadb}, nil
}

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
	c    *sql.Conn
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

func (c *myLink) Discard(context.Context) { discardSQLConn(c.c) }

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

func (r *myRows) Next() bool { return !r.done && len(r.cols) > 0 && r.rows.Next() }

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
		case myErrTimeLimit:
			code = errcode.DatabaseTimeout
		}
		return newQueryError(code, string(myErr.SQLState[:]), myErr.Message, 0, spec)
	}
	return transportQueryError(err, spec)
}
