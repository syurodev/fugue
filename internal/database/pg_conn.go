package database

import (
	"context"
	"encoding/hex"
	"errors"
	"fmt"
	"sync"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	pgNoticeKey     = "fugue.notices"
	pgCloseTimeout  = 5 * time.Second
	pgCancelTimeout = 5 * time.Second
	// pgCatalogBudget bounds the lookup of source tables and columns.
	pgCatalogBudget = 5 * time.Second
)

// OpenConn hijacks one connection from the pool: it is the session's own and
// the pool no longer counts it.
func (h *pgHandle) OpenConn(ctx context.Context) (Conn, error) {
	pc, err := h.pool.Acquire(ctx)
	if err != nil {
		return nil, classifyPg(err, h.spec)
	}
	conn := pc.Hijack()
	sink := &pgNotices{}
	conn.PgConn().CustomData()[pgNoticeKey] = sink
	return &pgLink{conn: conn, spec: h.spec, pool: h.pool, notices: sink}, nil
}

// pgNotices collects the notices a connection receives; pgx calls the handler
// from whichever goroutine reads.
type pgNotices struct {
	mu   sync.Mutex
	list noticeList
}

func (n *pgNotices) add(text string) {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.list.add(text)
}

func (n *pgNotices) take() []string {
	n.mu.Lock()
	defer n.mu.Unlock()
	out := n.list.items
	n.list.items = nil
	return out
}

// onPgNotice is the pgx notice handler of every connection of Fugue.
func onPgNotice(pc *pgconn.PgConn, n *pgconn.Notice) {
	if sink, ok := pc.CustomData()[pgNoticeKey].(*pgNotices); ok {
		sink.add(n.Severity + ": " + n.Message)
	}
}

type pgLink struct {
	conn    *pgx.Conn
	spec    *Spec
	pool    *pgxpool.Pool
	notices *pgNotices
}

// Query runs one statement with every result column in text format, so the
// server's own text for numbers, dates and the rest reaches the value encoder.
func (c *pgLink) Query(ctx context.Context, sql string) (RowSet, error) {
	c.notices.take()
	rows, err := c.conn.Query(ctx, sql, pgx.QueryExecModeExec, pgx.QueryResultFormats{pgx.TextFormatCode})
	if err != nil {
		return nil, queryError(err, c.spec)
	}
	rs := &pgRows{c: c, rows: rows}
	rs.cols = c.columns(ctx, rows.FieldDescriptions())
	return rs, nil
}

// Cancel ends the statement's context; pgx then sends the server a cancel
// request (CancelRequestContextWatcherHandler) and the connection stays usable.
func (c *pgLink) Cancel(_ context.Context, cancel context.CancelFunc) { cancel() }

func (c *pgLink) AbortsTxOnCancel() bool { return true }

func (c *pgLink) TxState() TxState {
	switch c.conn.PgConn().TxStatus() {
	case 'T':
		return TxState{Open: true}
	case 'E':
		return TxState{Open: true, Failed: true}
	}
	return TxState{}
}

// Trusted reads what the server pushed at startup and after every SET (it needs
// no round trip). client_encoding is pinned to UTF8 at startup (postgres.go), so
// only a SET in the session can change it, and a role or database setting cannot.
func (c *pgLink) Trusted() bool {
	pc := c.conn.PgConn()
	return pc.ParameterStatus("client_encoding") == "UTF8" && pc.ParameterStatus("standard_conforming_strings") == "on"
}

// ReadOnlyState says whether the connection's default_transaction_read_only is
// on. PostgreSQL 14 and later push it with every change, so it needs no round
// trip; an older server does not report it, and then SHOW answers when the
// connection is free to run a statement (canQuery). known is false when neither
// can say.
func (c *pgLink) ReadOnlyState(ctx context.Context, canQuery bool) (on, known bool) {
	if v := c.conn.PgConn().ParameterStatus("default_transaction_read_only"); v != "" {
		return v == "on", true
	}
	if !canQuery {
		return false, false
	}
	var v string
	if err := c.conn.QueryRow(ctx, "SHOW default_transaction_read_only").Scan(&v); err != nil {
		return false, false
	}
	return v == "on", true
}

// Refresh does nothing: PostgreSQL pushes every change of these settings.
func (c *pgLink) Refresh(context.Context) error { return nil }

func (c *pgLink) Discard(ctx context.Context) {
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), pgCloseTimeout)
	defer cancel()
	// The close error cannot be acted on: the connection is gone either way.
	if err := c.conn.Close(ctx); err != nil {
		return
	}
}

// columns describes the result columns, resolving each column's source table
// and nullability through the catalog of the pool (never the session, which may
// be in an aborted transaction).
func (c *pgLink) columns(ctx context.Context, fds []pgconn.FieldDescription) []ResultColumn {
	cols := make([]ResultColumn, len(fds))
	var oids []uint32
	for i := range fds {
		cols[i].Name = cleanName(fds[i].Name)
		cols[i].TypeName = c.typeName(fds[i].DataTypeOID)
		if fds[i].TableOID != 0 {
			oids = append(oids, fds[i].TableOID)
		}
	}
	if len(oids) > 0 {
		c.resolveSources(ctx, fds, cols, oids)
	}
	return cols
}

func (c *pgLink) typeName(oid uint32) string {
	if t, ok := c.conn.TypeMap().TypeForOID(oid); ok {
		return cleanName(t.Name)
	}
	return fmt.Sprintf("oid:%d", oid)
}

type pgSource struct {
	schema, table, column string
	notNull               bool
	relKind               string
	ancSchemas, ancTables []string
}

func (c *pgLink) resolveSources(ctx context.Context, fds []pgconn.FieldDescription, cols []ResultColumn, oids []uint32) {
	qctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), pgCatalogBudget)
	defer cancel()
	// One query: the source of each column and every ancestor of its relation, by
	// partition or by inheritance, so a leaf or a child can be judged by the names
	// of its parents (FUG-296).
	rows, err := c.pool.Query(qctx, `WITH RECURSIVE anc(rel, parent) AS (
			SELECT inhrelid, inhparent FROM pg_inherits WHERE inhrelid = ANY($1)
			UNION
			SELECT a.rel, i.inhparent FROM anc a JOIN pg_inherits i ON i.inhrelid = a.parent)
		SELECT a.attrelid, a.attnum, n.nspname, c.relname, a.attname, a.attnotnull, c.relkind::text,
			COALESCE((SELECT array_agg(n2.nspname::text ORDER BY c2.oid) FROM anc JOIN pg_class c2 ON c2.oid = anc.parent
				JOIN pg_namespace n2 ON n2.oid = c2.relnamespace WHERE anc.rel = a.attrelid), '{}'::text[]),
			COALESCE((SELECT array_agg(c2.relname::text ORDER BY c2.oid) FROM anc JOIN pg_class c2 ON c2.oid = anc.parent
				WHERE anc.rel = a.attrelid), '{}'::text[])
		FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid JOIN pg_namespace n ON n.oid = c.relnamespace
		WHERE a.attrelid = ANY($1) AND a.attnum > 0 AND NOT a.attisdropped`, oids)
	if err != nil {
		return // the sources are a convenience; the result stands without them
	}
	defer rows.Close()
	type key struct {
		rel uint32
		num int
	}
	found := map[key]pgSource{}
	for rows.Next() {
		var (
			k key
			s pgSource
		)
		if rows.Scan(&k.rel, &k.num, &s.schema, &s.table, &s.column, &s.notNull, &s.relKind, &s.ancSchemas, &s.ancTables) != nil {
			return
		}
		found[k] = s
	}
	for i := range fds {
		if s, ok := found[key{fds[i].TableOID, int(fds[i].TableAttributeNumber)}]; ok {
			nullable := !s.notNull
			cols[i].Nullable = &nullable
			cols[i].SourceSchema, cols[i].SourceTable, cols[i].SourceColumn = cleanName(s.schema), cleanName(s.table), cleanName(s.column)
			cols[i].SourceRelKind = s.relKind
			for j := range s.ancTables {
				if j < len(s.ancSchemas) {
					cols[i].SourceAncestors = append(cols[i].SourceAncestors, SourceTable{Schema: cleanName(s.ancSchemas[j]), Table: cleanName(s.ancTables[j])})
				}
			}
		}
	}
}

type pgRows struct {
	c    *pgLink
	rows pgx.Rows
	cols []ResultColumn
	done bool
}

func (r *pgRows) Columns() []ResultColumn { return r.cols }
func (r *pgRows) Next() bool              { return !r.done && r.rows.Next() }
func (r *pgRows) NextResultSet() bool     { return false }
func (r *pgRows) Err() error              { return queryErrorOrNil(r.rows.Err(), r.c.spec) }
func (r *pgRows) Scan(m ScanMode) ([]Value, error) {
	raw := r.rows.RawValues()
	fds := r.rows.FieldDescriptions()
	out := make([]Value, len(raw))
	for i, cell := range raw {
		if cell == nil {
			continue
		}
		out[i] = pgValue(fds[i].DataTypeOID, cell, m)
	}
	return out, nil
}

func (r *pgRows) Close(context.Context) Done {
	r.done = true
	r.rows.Close()
	tag := r.rows.CommandTag()
	d := Done{Notices: r.c.notices.take()}
	if tag.Insert() || tag.Update() || tag.Delete() || tag.Select() {
		d.RowsAffected, d.HasRowsAffected = tag.RowsAffected(), len(r.cols) == 0
	}
	return d
}

// pgValue encodes one non-null cell by its type (DB-14). The bytes are the
// server's text format.
func pgValue(oid uint32, raw []byte, m ScanMode) Value {
	switch oid {
	case pgtype.BoolOID:
		return boolValue(raw, m)
	case pgtype.Int2OID, pgtype.Int4OID, pgtype.Int8OID, pgtype.OIDOID, pgtype.XIDOID:
		return intValue(raw, m)
	case pgtype.NumericOID:
		return textValue(KindDecimal, raw, m)
	case pgtype.Float4OID, pgtype.Float8OID:
		return textValue(KindFloat, raw, m)
	case pgtype.ByteaOID:
		if b, ok := decodePgHex(raw); ok {
			return binaryValue(b, m)
		}
		return textValue(KindOther, raw, m)
	case pgtype.DateOID:
		return textValue(KindDate, raw, m)
	case pgtype.TimeOID, pgtype.TimetzOID:
		return textValue(KindTime, raw, m)
	case pgtype.TimestampOID, pgtype.TimestamptzOID:
		return textValue(KindTimestamp, raw, m)
	case pgtype.JSONOID, pgtype.JSONBOID:
		return textValue(KindJSON, raw, m)
	case pgtype.TextOID, pgtype.VarcharOID, pgtype.BPCharOID, pgtype.NameOID:
		return textValue(KindText, raw, m)
	}
	return textValue(KindOther, raw, m)
}

// queryError turns a pgx failure into the coded error of a statement.
func queryError(err error, spec *Spec) error {
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) {
		code := errcode.DatabaseQueryFailed
		if pgErr.Code == "57014" {
			code = errcode.Canceled
		}
		return newQueryError(code, pgErr.Code, pgErr.Message, int(pgErr.Position), spec)
	}
	return transportQueryError(err, spec)
}

func queryErrorOrNil(err error, spec *Spec) error {
	if err == nil {
		return nil
	}
	return queryError(err, spec)
}

// decodePgHex decodes a bytea in PostgreSQL's hex output format.
func decodePgHex(raw []byte) ([]byte, bool) {
	if len(raw) < 2 || raw[0] != '\\' || raw[1] != 'x' {
		return nil, false
	}
	out := make([]byte, (len(raw)-2)/2)
	if n, err := hex.Decode(out, raw[2:]); err != nil || n != len(out) {
		return nil, false
	}
	return out, true
}
