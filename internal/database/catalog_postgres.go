package database

import (
	"context"
	"errors"
	"math"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// pgPermissionDenied is the SQLSTATE of insufficient_privilege.
const pgPermissionDenied = "42501"

// The catalog queries read pg_catalog, not information_schema, which is slow and
// hides objects the role cannot use (database.mdx §8). Every value that comes
// from a caller or a server is a bound parameter; the queries are constants.
const (
	pgSchemasSQL = `SELECT n.nspname::text, left(COALESCE(obj_description(n.oid, 'pg_namespace'), ''), $2::int),
		has_schema_privilege(n.oid, 'USAGE')
		FROM pg_namespace n WHERE n.nspname !~ '^pg_' AND n.nspname <> 'information_schema'
		ORDER BY n.nspname LIMIT $1`

	pgSchemaUsableSQL = `SELECT has_schema_privilege(n.oid, 'USAGE') FROM pg_namespace n WHERE n.nspname = $1`

	pgRelationsSQL = `SELECT c.relname::text, c.relkind::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
		WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'S', 'f') ORDER BY c.relname LIMIT $2`

	pgRoutinesSQL = `SELECT p.proname::text, p.prokind::text FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
		WHERE n.nspname = $1 AND p.prokind IN ('f', 'p') ORDER BY p.proname, p.oid LIMIT $2`

	pgTableSQL = `SELECT c.oid::bigint, c.relkind::text, c.reltuples::float8,
		left(COALESCE(obj_description(c.oid, 'pg_class'), ''), $3::int), has_schema_privilege(n.oid, 'USAGE')
		FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
		WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p', 'v', 'm', 'f')`

	pgColumnsSQL = `SELECT a.attname::text, left(format_type(a.atttypid, a.atttypmod), $3::int), NOT a.attnotnull,
		left(COALESCE(pg_get_expr(d.adbin, d.adrelid), ''), $3::int), d.adbin IS NOT NULL,
		left(COALESCE(col_description(a.attrelid, a.attnum), ''), $4::int), a.attnum::int,
		a.attidentity::text, a.attgenerated::text
		FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
		WHERE a.attrelid = $1::bigint::oid AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum LIMIT $2`

	pgKeysSQL = `SELECT con.conname::text, con.contype::text,
		ARRAY(SELECT a.attname::text FROM unnest(con.conkey) WITH ORDINALITY k(attnum, ord)
			JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum ORDER BY k.ord LIMIT $2)
		FROM pg_constraint con WHERE con.conrelid = $1::bigint::oid AND con.contype IN ('p', 'u')
		ORDER BY con.conname, con.oid LIMIT $3`

	pgIndexesSQL = `SELECT ic.relname::text, i.indisunique, i.indisprimary, am.amname::text,
		left(pg_get_indexdef(i.indexrelid), $4::int),
		ARRAY(SELECT left(pg_get_indexdef(i.indexrelid, k, true), $4::int) FROM generate_series(1, i.indnkeyatts::int) k ORDER BY k LIMIT $2),
		EXISTS (SELECT 1 FROM pg_constraint c WHERE c.conindid = i.indexrelid AND c.contype IN ('p', 'u', 'x'))
		FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid JOIN pg_am am ON am.oid = ic.relam
		WHERE i.indrelid = $1::bigint::oid ORDER BY ic.relname LIMIT $3`

	pgChecksSQL = `SELECT con.conname::text, left(pg_get_constraintdef(con.oid), $3::int)
		FROM pg_constraint con WHERE con.conrelid = $1::bigint::oid AND con.contype IN ('c', 'x')
		ORDER BY con.conname, con.oid LIMIT $2`

	pgCurrentDatabaseSQL = `SELECT current_database()::text`

	pgViewDefSQL = `SELECT left(pg_get_viewdef($1::bigint::oid, true), $2::int)`

	pgColumnRefsSQL = `SELECT c.relname::text, c.relkind::text, a.attname::text, left(format_type(a.atttypid, a.atttypmod), $3::int)
		FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_attribute a ON a.attrelid = c.oid
		WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND a.attnum > 0 AND NOT a.attisdropped
		ORDER BY c.relname, a.attnum LIMIT $2`
)

// pgFKSelect is the shared select list of the two foreign key queries; they
// differ in one constant condition.
const pgFKSelect = `SELECT con.conname::text, ns.nspname::text, cl.relname::text,
		ARRAY(SELECT a.attname::text FROM unnest(con.conkey) WITH ORDINALITY k(attnum, ord)
			JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum ORDER BY k.ord LIMIT $2),
		rns.nspname::text, rcl.relname::text,
		ARRAY(SELECT a.attname::text FROM unnest(con.confkey) WITH ORDINALITY k(attnum, ord)
			JOIN pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.attnum ORDER BY k.ord LIMIT $2),
		con.confupdtype::text, con.confdeltype::text, has_schema_privilege(ns.oid, 'USAGE')
		FROM pg_constraint con
		JOIN pg_class cl ON cl.oid = con.conrelid JOIN pg_namespace ns ON ns.oid = cl.relnamespace
		JOIN pg_class rcl ON rcl.oid = con.confrelid JOIN pg_namespace rns ON rns.oid = rcl.relnamespace
		WHERE con.contype = 'f' AND `

const (
	pgFKOutgoingSQL = pgFKSelect + `con.conrelid = $1::bigint::oid ORDER BY con.conname, con.oid LIMIT $3`
	pgFKIncomingSQL = pgFKSelect + `con.confrelid = $1::bigint::oid ORDER BY ns.nspname, cl.relname, con.conname, con.oid LIMIT $3`
)

// pgRows runs one catalog query and passes every row to scan. denied is true
// when the server refused for lack of permission; the caller turns that into a
// warning.
func (h *pgHandle) pgRows(ctx context.Context, query string, args []any, scan func(pgx.Rows) error) (denied bool, err error) {
	rows, err := h.pool.Query(ctx, query, args...)
	if err == nil {
		defer rows.Close()
		for rows.Next() {
			if err = scan(rows); err != nil {
				break
			}
		}
		if err == nil {
			err = rows.Err()
		}
	}
	if err == nil {
		return false, nil
	}
	if errors.Is(err, errStopRead) {
		return false, nil
	}
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == pgPermissionDenied {
		return true, nil
	}
	return false, rowFailure(err, func(e error) *ConnectError { return classifyPg(e, h.spec) })
}

func (h *pgHandle) ReadSchemas(ctx context.Context) (*SchemaList, error) {
	out := &SchemaList{}
	denied, err := h.pgRows(ctx, pgSchemasSQL, []any{MaxSchemas + 1, MaxCatalogCommentBytes}, func(r pgx.Rows) error {
		var s SchemaInfo
		if scanErr := r.Scan(&s.Name.Name, &s.Comment, &s.Accessible); scanErr != nil {
			return wrapScan(scanErr)
		}
		out.Schemas = append(out.Schemas, s)
		return nil
	})
	if err != nil {
		return nil, err
	}
	if denied {
		out.Warnings = append(out.Warnings, Warning{Code: WarnPermissionDenied})
	}
	// The name is a label for a connection saved with no database, so a named
	// one costs no round trip. A failed read leaves it empty and the schemas
	// still list.
	if h.spec.Database != "" {
		return out, nil
	}
	if _, nameErr := h.pgRows(ctx, pgCurrentDatabaseSQL, nil, func(r pgx.Rows) error { return r.Scan(&out.Database) }); nameErr != nil {
		out.Database = ""
	}
	return out, nil
}

// schemaUsable reports whether the schema exists and the role may use it.
func (h *pgHandle) schemaUsable(ctx context.Context, schema string) (exists, usable bool, err error) {
	_, err = h.pgRows(ctx, pgSchemaUsableSQL, []any{schema}, func(r pgx.Rows) error {
		exists = true
		return r.Scan(&usable)
	})
	return exists, usable, err
}

// pgRelKind maps a pg_class relkind to an object kind.
func pgRelKind(relkind string) ObjectKind {
	switch relkind {
	case "v":
		return KindView
	case "m":
		return KindMaterializedView
	case "S":
		return KindSequence
	default:
		return KindTable
	}
}

func (h *pgHandle) ReadObjects(ctx context.Context, schema string) (*ObjectList, error) {
	out := &ObjectList{Schema: Ident{Name: schema}}
	exists, usable, err := h.schemaUsable(ctx, schema)
	switch {
	case err != nil:
		return nil, err
	case !exists:
		out.Warnings = append(out.Warnings, Warning{Code: WarnNotVisible, Schema: schema})
		return out, nil
	case !usable:
		out.Warnings = append(out.Warnings, Warning{Code: WarnPermissionDenied, Schema: schema})
		return out, nil
	}
	denied, err := h.pgRows(ctx, pgRelationsSQL, []any{schema, MaxObjects + 1}, func(r pgx.Rows) error {
		var name, kind string
		if scanErr := r.Scan(&name, &kind); scanErr != nil {
			return wrapScan(scanErr)
		}
		out.Objects = append(out.Objects, Object{Name: Ident{Name: name}, Kind: pgRelKind(kind)})
		return nil
	})
	if err != nil {
		return nil, err
	}
	deniedFn, err := h.pgRows(ctx, pgRoutinesSQL, []any{schema, MaxObjects + 1}, func(r pgx.Rows) error {
		var name, kind string
		if scanErr := r.Scan(&name, &kind); scanErr != nil {
			return wrapScan(scanErr)
		}
		k := KindFunction
		if kind == "p" {
			k = KindProcedure
		}
		out.Objects = append(out.Objects, Object{Name: Ident{Name: name}, Kind: k})
		return nil
	})
	if err != nil {
		return nil, err
	}
	if denied || deniedFn {
		out.Warnings = append(out.Warnings, Warning{Code: WarnPermissionDenied, Schema: schema})
	}
	return out, nil
}

func (h *pgHandle) ReadColumns(ctx context.Context, schema string) ([]ColumnRef, []Warning, error) {
	var out []ColumnRef
	var warns []Warning
	exists, usable, err := h.schemaUsable(ctx, schema)
	switch {
	case err != nil:
		return nil, nil, err
	case !exists:
		return nil, []Warning{{Code: WarnNotVisible, Schema: schema}}, nil
	case !usable:
		return nil, []Warning{{Code: WarnPermissionDenied, Schema: schema}}, nil
	}
	denied, err := h.pgRows(ctx, pgColumnRefsSQL, []any{schema, MaxCompletionColumns + 1, MaxCatalogCommentBytes + 1}, func(r pgx.Rows) error {
		var c ColumnRef
		var kind string
		if scanErr := r.Scan(&c.Table, &kind, &c.Column, &c.Type); scanErr != nil {
			return wrapScan(scanErr)
		}
		c.Kind = pgRelKind(kind)
		out = append(out, c)
		return nil
	})
	if err != nil {
		return nil, nil, err
	}
	if denied {
		warns = append(warns, Warning{Code: WarnPermissionDenied, Schema: schema})
	}
	return out, warns, nil
}

// pgTarget is what a table lookup resolves.
type pgTarget struct {
	oid     int64
	kind    ObjectKind
	relkind string
	rows    int64
	cmt     string
	usable  bool
	// textCap is the most characters read of a default, comment, type or
	// definition. The query reads one more than the caller keeps, so a longer
	// text is seen as cut. budget, when set, is the DDL's byte budget.
	textCap int
	budget  *textBudget
	// skipIncoming leaves out the foreign keys other tables hold on this one.
	skipIncoming bool
}

// errStopRead ends a catalog read early without failing it: the DDL budget ran
// out and the result is already known to be unusable.
var errStopRead = errors.New("stop reading rows")

func (h *pgHandle) lookup(ctx context.Context, schema, table string) (*pgTarget, error) {
	var t *pgTarget
	_, err := h.pgRows(ctx, pgTableSQL, []any{schema, table, MaxCatalogCommentBytes + 1}, func(r pgx.Rows) error {
		var tuples float64
		t = &pgTarget{textCap: MaxCatalogCommentBytes + 1}
		if scanErr := r.Scan(&t.oid, &t.relkind, &tuples, &t.cmt, &t.usable); scanErr != nil {
			return wrapScan(scanErr)
		}
		t.kind = pgRelKind(t.relkind)
		t.rows = -1
		if tuples >= 0 && tuples < math.MaxInt64 {
			t.rows = int64(tuples)
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	if t == nil {
		return nil, errcode.New(errcode.NotFound, "no such table or view")
	}
	return t, nil
}

func pgAction(c string) string {
	switch c {
	case "r":
		return "RESTRICT"
	case "c":
		return "CASCADE"
	case "n":
		return "SET NULL"
	case "d":
		return "SET DEFAULT"
	default:
		return "NO ACTION"
	}
}

func identsOf(names []string) []Ident {
	out := make([]Ident, len(names))
	for i, n := range names {
		out[i] = Ident{Name: n}
	}
	return out
}

func (h *pgHandle) ReadTable(ctx context.Context, schema, table string) (*TableDescription, error) {
	t, err := h.lookup(ctx, schema, table)
	if err != nil {
		return nil, err
	}
	return h.readTable(ctx, t, schema, table)
}

// readTable describes an object that lookup already found.
func (h *pgHandle) readTable(ctx context.Context, t *pgTarget, schema, table string) (*TableDescription, error) {
	d := &TableDescription{
		Schema: Ident{Name: schema}, Name: Ident{Name: table}, Kind: t.kind, Comment: t.cmt, EstimatedRows: t.rows,
	}
	if !t.usable {
		d.Warnings = append(d.Warnings, Warning{Code: WarnPermissionDenied, Schema: schema, Object: table})
		return d, nil
	}
	steps := []func(context.Context, *pgTarget, *TableDescription) (bool, error){h.readColumns, h.readKeys, h.readIndexes, h.readOutgoing}
	if !t.skipIncoming {
		steps = append(steps, h.readIncoming)
	}
	for _, step := range steps {
		denied, err := step(ctx, t, d)
		if err != nil {
			return nil, err
		}
		if denied {
			d.Warnings = append(d.Warnings, Warning{Code: WarnPermissionDenied, Schema: schema, Object: table})
		}
	}
	limitTable(d)
	return d, nil
}

func (h *pgHandle) readColumns(ctx context.Context, t *pgTarget, d *TableDescription) (bool, error) {
	return h.pgRows(ctx, pgColumnsSQL, []any{t.oid, MaxTableColumns + 1, t.textCap, t.textCap}, func(r pgx.Rows) error {
		var c Column
		var identity, generated string
		if scanErr := r.Scan(&c.Name.Name, &c.Type, &c.Nullable, &c.Default, &c.HasDefault, &c.Comment, &c.Ordinal, &identity, &generated); scanErr != nil {
			return wrapScan(scanErr)
		}
		switch {
		case generated == "s":
			c.Generated, c.HasDefault = generatedStored, false
		case identity == "a":
			c.Generated = "identity_always"
		case identity == "d":
			c.Generated = "identity_default"
		}
		d.Columns = append(d.Columns, c)
		if t.budget != nil && !t.budget.spend(len(c.Name.Name)+len(c.Type)+len(c.Default)) {
			return errStopRead
		}
		return nil
	})
}

func (h *pgHandle) readKeys(ctx context.Context, t *pgTarget, d *TableDescription) (bool, error) {
	return h.pgRows(ctx, pgKeysSQL, []any{t.oid, MaxKeyColumns, MaxTableIndexes + 1}, func(r pgx.Rows) error {
		var name, kind string
		var cols []string
		if scanErr := r.Scan(&name, &kind, &cols); scanErr != nil {
			return wrapScan(scanErr)
		}
		k := Key{Name: name, Columns: identsOf(cols)}
		if kind == "p" {
			d.PrimaryKey = &k
		} else {
			d.UniqueKeys = append(d.UniqueKeys, k)
		}
		return nil
	})
}

func (h *pgHandle) readIndexes(ctx context.Context, t *pgTarget, d *TableDescription) (bool, error) {
	return h.pgRows(ctx, pgIndexesSQL, []any{t.oid, MaxKeyColumns, MaxTableIndexes + 1, t.textCap}, func(r pgx.Rows) error {
		var ix Index
		if scanErr := r.Scan(&ix.Name, &ix.Unique, &ix.Primary, &ix.Method, &ix.Definition, &ix.Columns, &ix.Constraint); scanErr != nil {
			return wrapScan(scanErr)
		}
		d.Indexes = append(d.Indexes, ix)
		if t.budget != nil && !t.budget.spend(len(ix.Definition)) {
			return errStopRead
		}
		return nil
	})
}

func (h *pgHandle) readOutgoing(ctx context.Context, t *pgTarget, d *TableDescription) (bool, error) {
	return h.readFKs(ctx, pgFKOutgoingSQL, t, FKOutgoing, d)
}

func (h *pgHandle) readIncoming(ctx context.Context, t *pgTarget, d *TableDescription) (bool, error) {
	return h.readFKs(ctx, pgFKIncomingSQL, t, FKIncoming, d)
}

// readFKs reads one direction of foreign keys. An incoming key held by a table
// in a schema the role may not use is left out and reported.
func (h *pgHandle) readFKs(ctx context.Context, query string, t *pgTarget, dir FKDirection, d *TableDescription) (bool, error) {
	return h.pgRows(ctx, query, []any{t.oid, MaxKeyColumns, MaxTableIndexes + 1}, func(r pgx.Rows) error {
		var fk ForeignKey
		var cols, refCols []string
		var upd, del string
		var usable bool
		if scanErr := r.Scan(&fk.Name, &fk.Schema.Name, &fk.Table.Name, &cols, &fk.RefSchema.Name, &fk.RefTable.Name, &refCols, &upd, &del, &usable); scanErr != nil {
			return wrapScan(scanErr)
		}
		fk.Direction, fk.Columns, fk.RefColumns = dir, identsOf(cols), identsOf(refCols)
		fk.OnUpdate, fk.OnDelete = pgAction(upd), pgAction(del)
		if dir == FKOutgoing {
			d.ForeignKeys = append(d.ForeignKeys, fk)
			return nil
		}
		if !usable {
			d.Warnings = append(d.Warnings, Warning{Code: WarnPermissionDenied, Schema: fk.Schema.Name})
			return nil
		}
		d.ReferencedBy = append(d.ReferencedBy, fk)
		return nil
	})
}

var _ Catalog = (*pgHandle)(nil)
