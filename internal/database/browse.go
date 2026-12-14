package database

import (
	"context"
	"encoding/hex"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Limits of the table workbench (database.mdx §6).
const (
	// BrowseRowCap is the rows the Data tab reads; a table with more is cut and
	// the client suggests an export.
	BrowseRowCap = 50000
	// MaxFilterBytes is the longest WHERE filter.
	MaxFilterBytes = 64 << 10
	// MaxCountsPerConnection is the most row counts one connection runs at once; another is refused with database.session_busy.
	MaxCountsPerConnection = 4
)

// FKJump asks to open the table a foreign key points to, at the row the bound
// values name. The key and its columns come from the catalog of the table that
// holds the foreign key; only the values come from the caller.
type FKJump struct {
	SourceSchema, SourceTable string
	// Name is the outgoing foreign key of the source table.
	Name string
	// Values are the cells of the key columns, in the key's column order.
	Values []Value
}

// BrowseInput is a BrowseTable request.
type BrowseInput struct {
	SessionID, WorkspaceID string
	Schema, Table          string
	// Filter is the user's own SQL condition, sent as typed.
	Filter string
	// SortColumn indexes the described columns of the table; -1 means no sort.
	SortColumn   int
	SortDesc     bool
	PageRows     int
	Acknowledged bool
	// FK, when set, replaces Filter with a condition built from the key.
	FK *FKJump
}

// BrowseOutput is the first page of a table and the filter that produced it.
type BrowseOutput struct {
	QueryID string
	Result  Result
	// AppliedFilter is the condition the host used: the user's filter, or the
	// one built from a foreign key.
	AppliedFilter string
	// NoBackslashEscapes says the MySQL session runs with NO_BACKSLASH_ESCAPES, so a client that writes a string literal for it must not escape a backslash.
	NoBackslashEscapes bool
}

// CountInput is a CountRows request.
type CountInput struct {
	SessionID, WorkspaceID string
	Schema, Table          string
	Filter                 string
}

// CountOutput is an exact row count; a statement the server refused or that was
// canceled is in Err.
type CountOutput struct {
	Rows int64
	Err  *StatementError
}

// BrowseTable reads a table through the session: SELECT * with the user's
// filter and one sort column, as a cursor FetchPage and FetchCell continue. The
// table and the column come from the catalog, never from the request's text
// (DB-15); the filter may not end the statement.
func (s *Service) BrowseTable(ctx context.Context, in *BrowseInput) (BrowseOutput, error) {
	sess, c, err := s.sessionFor(ctx, in.SessionID, in.WorkspaceID)
	if err != nil {
		return BrowseOutput{}, err
	}
	d, err := s.DescribeTable(ctx, sess.connID, in.WorkspaceID, sess.database, in.Schema, in.Table)
	if err != nil {
		return BrowseOutput{}, err
	}
	noBackslash, trusted, err := s.sessionRules(ctx, sess, c.Engine)
	if err != nil {
		return BrowseOutput{}, err
	}
	if !trusted {
		return BrowseOutput{}, errUntrusted()
	}
	filter, err := s.browseFilter(ctx, sess, c.Engine, noBackslash, d, in.Filter, in.FK)
	if err != nil {
		return BrowseOutput{}, err
	}
	if in.SortColumn >= len(d.Columns) || in.SortColumn < -1 {
		return BrowseOutput{}, errcode.New(errcode.InvalidArgument, "the sort column is not a column of the table")
	}
	sql := "SELECT * FROM " + qualified(c.Engine, d)
	sql += whereClause(filter)
	if in.SortColumn >= 0 {
		sql += " ORDER BY " + quoteIdent(c.Engine, d.Columns[in.SortColumn].Name.Name)
		if in.SortDesc {
			sql += " DESC"
		}
	}
	sql += " LIMIT " + strconv.Itoa(BrowseRowCap+1)
	if err = checkBrowseSQL(sql, c.Engine); err != nil {
		return BrowseOutput{}, err
	}
	out, err := s.RunQuery(ctx, &RunInput{
		SessionID: in.SessionID, WorkspaceID: in.WorkspaceID, SQL: sql,
		PageRows: in.PageRows, Acknowledged: in.Acknowledged, Source: SourceUser, browse: true,
	})
	if err != nil {
		return BrowseOutput{}, err
	}
	// The statement was checked to be one, so one result comes back.
	return BrowseOutput{QueryID: out.QueryID, Result: out.Results[0], AppliedFilter: filter, NoBackslashEscapes: noBackslash}, nil
}

// CountRows counts the rows a filter keeps. It runs on a connection of its own,
// so the session's cursor stays open and the grid keeps scrolling, and CancelQuery
// (which stops the session's statement) leaves it alone. The caller cancels a count
// by canceling the call, or by closing the session. Counting a big table can take
// long, so the client asks explicitly.
func (s *Service) CountRows(ctx context.Context, in *CountInput) (CountOutput, error) {
	sess, c, err := s.sessionFor(ctx, in.SessionID, in.WorkspaceID)
	if err != nil {
		return CountOutput{}, err
	}
	d, err := s.DescribeTable(ctx, sess.connID, in.WorkspaceID, sess.database, in.Schema, in.Table)
	if err != nil {
		return CountOutput{}, err
	}
	filter, err := s.browseFilter(ctx, sess, c.Engine, false, d, in.Filter, nil)
	if err != nil {
		return CountOutput{}, err
	}
	sql := "SELECT COUNT(*) FROM " + qualified(c.Engine, d) + whereClause(filter)
	if err = checkBrowseSQL(sql, c.Engine); err != nil {
		return CountOutput{}, err
	}
	if err = s.sessions.reserveCount(sess.connID); err != nil {
		return CountOutput{}, err
	}
	defer s.sessions.releaseCount(sess.connID)
	lease, err := s.acquireFor(ctx, c, in.WorkspaceID, sess.database)
	if err != nil {
		return CountOutput{}, err
	}
	defer lease.Release()
	octx, cancelOpen := context.WithTimeout(ctx, ConnectTimeout)
	conn, err := lease.Handle().OpenConn(octx)
	cancelOpen()
	if err != nil {
		return CountOutput{}, errcode.Wrap(errcode.CodeOf(err), "open a count connection", err)
	}
	defer conn.Discard(ctx)
	return countOn(ctx, sess, conn, sql)
}

// countOn runs the count on a connection of its own. What counts is that
// connection's state, not the session's (a server init_connect can set another
// charset): the filter is user text, and the count is only a read if the server
// reads it the way the classifier did.
func countOn(ctx context.Context, sess *session, conn Conn, sql string) (CountOutput, error) {
	if !conn.Trusted() {
		return CountOutput{}, errUntrusted()
	}
	runCtx, cancel := context.WithCancel(context.WithoutCancel(ctx))
	defer cancel()
	if err := sess.beginCount(cancel, conn); err != nil {
		return CountOutput{}, err
	}
	defer sess.endCount()
	stop := context.AfterFunc(ctx, func() { conn.Cancel(ctx, cancel) })
	defer stop()
	return readCount(runCtx, conn, sql), nil
}

// readCount runs the count and reads its one cell.
func readCount(ctx context.Context, conn Conn, sql string) CountOutput {
	rs, err := conn.Query(ctx, sql)
	if err != nil {
		return CountOutput{Err: statementError(err)}
	}
	var n int64
	if rs.Next() {
		vals, scanErr := rs.Scan(PageMode())
		if scanErr != nil || len(vals) != 1 {
			rs.Close(ctx)
			return CountOutput{Err: &StatementError{Code: errcode.DatabaseQueryFailed}}
		}
		n = countOf(&vals[0])
	}
	failure := rs.Err()
	rs.Close(ctx)
	if failure != nil {
		return CountOutput{Err: statementError(failure)}
	}
	return CountOutput{Rows: n}
}

// countOf is the integer of a COUNT cell; the drivers return it as an integer,
// or as text beyond 2^53.
func countOf(v *Value) int64 {
	if v.Kind == KindInt {
		return v.Int
	}
	n, err := strconv.ParseInt(v.Text, 10, 64)
	if err != nil {
		return 0
	}
	return n
}

// browseFilter returns the condition of a request: the user's filter after it
// passed the single-statement rule, or the one built from a foreign key.
func (s *Service) browseFilter(ctx context.Context, sess *session, engine Engine, noBackslash bool, d *TableDescription, filter string, fk *FKJump) (string, error) {
	if fk != nil {
		return s.fkFilter(ctx, sess, engine, noBackslash, d, fk)
	}
	if len(filter) > MaxFilterBytes {
		return "", errcode.New(errcode.DatabaseSQLTooLarge, "the filter is too large")
	}
	filter = strings.TrimSpace(filter)
	if filter == "" {
		return "", nil
	}
	// The filter is the user's own SQL. It may not end the statement it sits in,
	// so a second statement is refused before the SQL is built.
	if len(classify.Split(filter, kindDialect(engine))) != 1 {
		return "", errcode.New(errcode.DatabaseInvalidFilter, "the filter must be one condition, not several statements")
	}
	if sess.database != "" {
		if err := refuseOnBrowseOnly(filter, engine); err != nil {
			return "", err
		}
	}
	return filter, nil
}

// fkFilter builds "key = value AND ..." from the foreign key's own metadata. The
// key must be an outgoing key of the source table that points at d.
func (s *Service) fkFilter(ctx context.Context, sess *session, engine Engine, noBackslash bool, d *TableDescription, fk *FKJump) (string, error) {
	src, err := s.DescribeTable(ctx, sess.connID, sess.workspaceID, sess.database, fk.SourceSchema, fk.SourceTable)
	if err != nil {
		return "", err
	}
	for i := range src.ForeignKeys {
		key := &src.ForeignKeys[i]
		if key.Name != fk.Name || key.Direction != FKOutgoing {
			continue
		}
		if key.RefSchema.Name != d.Schema.Name || key.RefTable.Name != d.Name.Name {
			break
		}
		return keyCondition(engine, noBackslash, key.RefColumns, fk.Values)
	}
	return "", errcode.New(errcode.InvalidArgument, "the foreign key does not lead to this table")
}

// The values are escaped literals, not parameters: BrowseTable builds one SQL text for the session's connection, which has no parameter
// channel (DB-15). Every kind is a number, a boolean, hex digits that were checked, or a string escaped for the engine and the session's mode.
// keyCondition binds each value of a key to its column. A NULL or a cut value
// names no row, so it is refused.
func keyCondition(engine Engine, noBackslash bool, cols []Ident, values []Value) (string, error) {
	if len(cols) != len(values) {
		return "", errcode.New(errcode.InvalidArgument, "the foreign key does not lead to this table")
	}
	w := &sqlWriter{engine: engine, noBackslash: noBackslash}
	parts := make([]string, len(cols))
	for j := range cols {
		v := &values[j]
		if v.Kind == KindNull || v.Truncated || (v.Kind == KindBinary && v.Len > BinaryPreviewBytes) {
			return "", errcode.New(errcode.InvalidArgument, "a key value is null or was cut")
		}
		// A binary literal is written as hex digits between quotes, so anything else would end the literal.
		if _, hexErr := hex.DecodeString(v.Text); v.Kind == KindBinary && hexErr != nil {
			return "", errcode.New(errcode.InvalidArgument, "a binary key value is not hex")
		}
		parts[j] = w.quote(cols[j].Name) + " = " + w.literal(v)
	}
	return strings.Join(parts, " AND "), nil
}

// whereClause wraps a filter; the newline ends a line comment the filter may
// end with, so it cannot swallow the closing parenthesis.
func whereClause(filter string) string {
	if filter == "" {
		return ""
	}
	return " WHERE (" + filter + "\n)"
}

// checkBrowseSQL is the last guard: whatever the filter held, the statement the
// host built is one read statement.
func checkBrowseSQL(sql string, engine Engine) error {
	stmts := classify.Split(sql, kindDialect(engine))
	if len(stmts) != 1 || stmts[0].Kind != classify.Read {
		return errcode.New(errcode.DatabaseInvalidFilter, "the filter must be one condition, not several statements")
	}
	return nil
}

func quoteIdent(engine Engine, parts ...string) string {
	return (&sqlWriter{engine: engine}).quote(parts...)
}

func qualified(engine Engine, d *TableDescription) string {
	return quoteIdent(engine, d.Schema.Name, d.Name.Name)
}

// errUntrusted refuses a statement the host would build or check on a session
// whose character set or string rules differ from what the classifier assumes.
func errUntrusted() error {
	return errcode.New(errcode.DatabaseInvalidFilter, "the session's character set is not UTF-8, so the statement cannot be checked; run SET NAMES utf8mb4 (PostgreSQL: SET client_encoding = 'UTF8') first")
}

// requireTrusted refuses with errUntrusted unless the session reads SQL the way
// the classifier assumes. The caller holds the run slot. A MySQL session whose
// state is stale needs a connection with no cursor open to read it again.
func (s *Service) requireTrusted(ctx, runCtx context.Context, sess *session) error {
	if sess.stale {
		s.closeCursor(ctx, sess)
	}
	if !sess.trusted(runCtx) {
		return errUntrusted()
	}
	return nil
}

// sessionRules reads, from the session itself every time (a statement may SET
// them), how the server will read the filter: whether the session runs with
// NO_BACKSLASH_ESCAPES (MySQL), which changes what a string literal means, and
// whether the classifier's assumptions hold (see session.trusted). It takes the
// session's run slot for the one query.
func (s *Service) sessionRules(ctx context.Context, sess *session, engine Engine) (noBackslash, trusted bool, err error) {
	runCtx, cancel := context.WithCancel(context.WithoutCancel(ctx))
	defer cancel()
	if err = sess.begin(cancel, s.clk.Now()); err != nil {
		return false, false, err
	}
	defer func() { sess.end(s.clk.Now()) }()
	// A MySQL connection cannot start a statement while a cursor is still being read.
	s.closeCursor(ctx, sess)
	if engine != EngineMySQL {
		return false, sess.trusted(runCtx), nil
	}
	st, err := readMySQLState(runCtx, sess.conn)
	if err != nil {
		return false, false, err
	}
	return st.noBackslashEsc, st.trusted(), nil
}
