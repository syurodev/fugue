package database

import (
	"context"
	"database/sql"
	"errors"
	"sort"

	"github.com/go-sql-driver/mysql"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// MySQL error numbers for a missing privilege.
const (
	myErrTableAccessDenied  = 1142
	myErrColumnAccessDenied = 1143
	myErrSpecificAccess     = 1227
	myErrRoutineDenied      = 1370
)

// The catalog queries read information_schema with bound parameters (database.mdx
// §8). MySQL lists only what the user holds a privilege on, so a schema the user
// may not see is simply absent.
const (
	mySchemasSQL = `SELECT schema_name FROM information_schema.schemata
		WHERE schema_name NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys')
		ORDER BY schema_name LIMIT ?`

	mySchemaVisibleSQL = `SELECT 1 FROM information_schema.schemata WHERE schema_name = ?`

	myRelationsSQL = `SELECT table_name, table_type FROM information_schema.tables WHERE table_schema = ?
		ORDER BY table_name LIMIT ?`

	myRoutinesSQL = `SELECT routine_name, routine_type FROM information_schema.routines WHERE routine_schema = ?
		ORDER BY routine_name, specific_name LIMIT ?`

	myTableSQL = `SELECT table_type, table_rows, LEFT(table_comment, ?) FROM information_schema.tables
		WHERE table_schema = ? AND table_name = ?`

	myColumnsSQL = `SELECT column_name, LEFT(column_type, ?), is_nullable, LEFT(column_default, ?), LEFT(column_comment, ?), ordinal_position, extra, LEFT(generation_expression, ?)
		FROM information_schema.columns WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position LIMIT ?`

	myIndexesSQL = `SELECT index_name, non_unique, column_name, index_type FROM information_schema.statistics
		WHERE table_schema = ? AND table_name = ? ORDER BY index_name, seq_in_index LIMIT ?`

	myColumnRefsSQL = `SELECT c.table_name, t.table_type, c.column_name, LEFT(c.column_type, ?) FROM information_schema.columns c
		JOIN information_schema.tables t ON t.table_schema = c.table_schema AND t.table_name = c.table_name
		WHERE c.table_schema = ? ORDER BY c.table_name, c.ordinal_position LIMIT ?`
)

const myFKSelect = `SELECT k.constraint_name, k.table_schema, k.table_name, k.column_name,
		k.referenced_table_schema, k.referenced_table_name, k.referenced_column_name, r.update_rule, r.delete_rule
		FROM information_schema.key_column_usage k
		JOIN information_schema.referential_constraints r
			ON r.constraint_schema = k.constraint_schema AND r.constraint_name = k.constraint_name AND r.table_name = k.table_name
		WHERE k.referenced_table_name IS NOT NULL AND `

const (
	myFKOutgoingSQL = myFKSelect + `k.table_schema = ? AND k.table_name = ? ORDER BY k.constraint_name, k.ordinal_position LIMIT ?`
	myFKIncomingSQL = myFKSelect + `k.referenced_table_schema = ? AND k.referenced_table_name = ?
		ORDER BY k.table_schema, k.table_name, k.constraint_name, k.ordinal_position LIMIT ?`
)

// myRows runs one catalog query and passes every row to scan. denied is true
// when the server refused for lack of privilege.
func (h *myHandle) myRows(ctx context.Context, query string, args []any, scan func(*sql.Rows) error) (denied bool, err error) {
	rows, err := h.db.QueryContext(ctx, query, args...)
	if err == nil {
		defer closeRows(rows)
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
	var myErr *mysql.MySQLError
	if errors.As(err, &myErr) {
		switch myErr.Number {
		case myErrTableAccessDenied, myErrColumnAccessDenied, myErrSpecificAccess, myErrRoutineDenied, myErrAccessDeniedDB:
			return true, nil
		}
	}
	return false, rowFailure(err, func(e error) *ConnectError { return classifyMy(e, h.spec) })
}

func (h *myHandle) ReadSchemas(ctx context.Context) (*SchemaList, error) {
	out := &SchemaList{}
	denied, err := h.myRows(ctx, mySchemasSQL, []any{MaxSchemas + 1}, func(r *sql.Rows) error {
		s := SchemaInfo{Accessible: true}
		if scanErr := r.Scan(&s.Name.Name); scanErr != nil {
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
	return out, nil
}

// schemaVisible reports whether information_schema shows the schema to the user.
func (h *myHandle) schemaVisible(ctx context.Context, schema string) (bool, error) {
	seen := false
	_, err := h.myRows(ctx, mySchemaVisibleSQL, []any{schema}, func(*sql.Rows) error { seen = true; return nil })
	return seen, err
}

func myKind(tableType string) ObjectKind {
	switch tableType {
	case "VIEW", "SYSTEM VIEW":
		return KindView
	case "SEQUENCE":
		return KindSequence
	default:
		return KindTable
	}
}

func (h *myHandle) ReadObjects(ctx context.Context, schema string) (*ObjectList, error) {
	out := &ObjectList{Schema: Ident{Name: schema}}
	seen, err := h.schemaVisible(ctx, schema)
	if err != nil {
		return nil, err
	}
	if !seen {
		out.Warnings = append(out.Warnings, Warning{Code: WarnNotVisible, Schema: schema})
		return out, nil
	}
	denied, err := h.myRows(ctx, myRelationsSQL, []any{schema, MaxObjects + 1}, func(r *sql.Rows) error {
		var name, typ string
		if scanErr := r.Scan(&name, &typ); scanErr != nil {
			return wrapScan(scanErr)
		}
		out.Objects = append(out.Objects, Object{Name: Ident{Name: name}, Kind: myKind(typ)})
		return nil
	})
	if err != nil {
		return nil, err
	}
	deniedFn, err := h.myRows(ctx, myRoutinesSQL, []any{schema, MaxObjects + 1}, func(r *sql.Rows) error {
		var name, typ string
		if scanErr := r.Scan(&name, &typ); scanErr != nil {
			return wrapScan(scanErr)
		}
		k := KindFunction
		if typ == "PROCEDURE" {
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

func (h *myHandle) ReadColumns(ctx context.Context, schema string) ([]ColumnRef, []Warning, error) {
	seen, err := h.schemaVisible(ctx, schema)
	if err != nil {
		return nil, nil, err
	}
	if !seen {
		return nil, []Warning{{Code: WarnNotVisible, Schema: schema}}, nil
	}
	var out []ColumnRef
	var warns []Warning
	denied, err := h.myRows(ctx, myColumnRefsSQL, []any{MaxCatalogCommentBytes + 1, schema, MaxCompletionColumns + 1}, func(r *sql.Rows) error {
		var c ColumnRef
		var typ string
		if scanErr := r.Scan(&c.Table, &typ, &c.Column, &c.Type); scanErr != nil {
			return wrapScan(scanErr)
		}
		c.Kind = myKind(typ)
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

// myTarget is what a table lookup resolves.
type myTarget struct {
	kind ObjectKind
	rows int64
	cmt  string
}

func (h *myHandle) lookup(ctx context.Context, schema, table string) (*myTarget, error) {
	var t *myTarget
	_, err := h.myRows(ctx, myTableSQL, []any{MaxCatalogCommentBytes + 1, schema, table}, func(r *sql.Rows) error {
		var typ string
		var rows sql.NullInt64
		t = &myTarget{rows: -1}
		if scanErr := r.Scan(&typ, &rows, &t.cmt); scanErr != nil {
			return wrapScan(scanErr)
		}
		t.kind = myKind(typ)
		if t.kind == KindView {
			// information_schema puts the word VIEW where a table's comment goes.
			t.cmt = ""
		}
		if rows.Valid {
			t.rows = rows.Int64
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	if t == nil || t.kind == KindSequence {
		return nil, errcode.New(errcode.NotFound, "no such table or view")
	}
	return t, nil
}

func (h *myHandle) ReadTable(ctx context.Context, schema, table string) (*TableDescription, error) {
	t, err := h.lookup(ctx, schema, table)
	if err != nil {
		return nil, err
	}
	d := &TableDescription{
		Schema: Ident{Name: schema}, Name: Ident{Name: table}, Kind: t.kind,
		Comment: t.cmt, EstimatedRows: t.rows,
	}
	for _, step := range []func(context.Context, string, string, *TableDescription) (bool, error){h.readColumns, h.readIndexes, h.readOutgoing, h.readIncoming} {
		denied, err := step(ctx, schema, table, d)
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

func (h *myHandle) readColumns(ctx context.Context, schema, table string, d *TableDescription) (bool, error) {
	// One character more than is kept, so a longer text is seen as cut.
	const cap1 = MaxCatalogCommentBytes + 1
	return h.myRows(ctx, myColumnsSQL, []any{cap1, cap1, cap1, cap1, schema, table, MaxTableColumns + 1}, func(r *sql.Rows) error {
		var c Column
		var nullable string
		var def, genExpr sql.NullString
		var extra string
		if scanErr := r.Scan(&c.Name.Name, &c.Type, &nullable, &def, &c.Comment, &c.Ordinal, &extra, &genExpr); scanErr != nil {
			return wrapScan(scanErr)
		}
		c.Nullable = nullable == "YES"
		c.Default, c.HasDefault = def.String, def.Valid
		if c.Nullable && def.String == "NULL" {
			// MariaDB spells a missing default of a nullable column as the bare word.
			c.Default, c.HasDefault = "", false
		}
		if genExpr.Valid && genExpr.String != "" {
			c.Generated, c.Default, c.HasDefault = generatedStored, genExpr.String, false
		}
		d.Columns = append(d.Columns, c)
		return nil
	})
}

func (h *myHandle) readIndexes(ctx context.Context, schema, table string, d *TableDescription) (bool, error) {
	byName := map[string]*Index{}
	var order []string
	denied, err := h.myRows(ctx, myIndexesSQL, []any{schema, table, MaxTableIndexes*MaxKeyColumns + 1}, func(r *sql.Rows) error {
		var name, method string
		var nonUnique int
		var col sql.NullString
		if scanErr := r.Scan(&name, &nonUnique, &col, &method); scanErr != nil {
			return wrapScan(scanErr)
		}
		ix, ok := byName[name]
		if !ok {
			ix = &Index{Name: name, Method: method, Unique: nonUnique == 0, Primary: name == "PRIMARY"}
			ix.Constraint = ix.Unique
			byName[name] = ix
			order = append(order, name)
		}
		if len(ix.Columns) < MaxKeyColumns {
			ix.Columns = append(ix.Columns, col.String)
			if !col.Valid {
				ix.Columns[len(ix.Columns)-1] = "(expression)"
			}
		}
		return nil
	})
	if err != nil {
		return false, err
	}
	sort.Strings(order)
	for _, n := range order {
		ix := byName[n]
		d.Indexes = append(d.Indexes, *ix)
		key := Key{Name: ix.Name, Columns: identsOf(ix.Columns)}
		switch {
		case ix.Primary:
			d.PrimaryKey = &key
		case ix.Unique:
			d.UniqueKeys = append(d.UniqueKeys, key)
		}
	}
	return denied, nil
}

func (h *myHandle) readOutgoing(ctx context.Context, schema, table string, d *TableDescription) (bool, error) {
	return h.readFKs(ctx, myFKOutgoingSQL, schema, table, FKOutgoing, d)
}

func (h *myHandle) readIncoming(ctx context.Context, schema, table string, d *TableDescription) (bool, error) {
	return h.readFKs(ctx, myFKIncomingSQL, schema, table, FKIncoming, d)
}

// readFKs reads one direction of foreign keys; the rows of one key are one per
// column and are grouped by constraint and table.
func (h *myHandle) readFKs(ctx context.Context, query, schema, table string, dir FKDirection, d *TableDescription) (bool, error) {
	var keys []*ForeignKey
	idx := map[[3]string]*ForeignKey{}
	denied, err := h.myRows(ctx, query, []any{schema, table, MaxTableIndexes*MaxKeyColumns + 1}, func(r *sql.Rows) error {
		var name, ts, tn, col, rs, rt, rc, upd, del string
		if scanErr := r.Scan(&name, &ts, &tn, &col, &rs, &rt, &rc, &upd, &del); scanErr != nil {
			return wrapScan(scanErr)
		}
		k := [3]string{ts, tn, name}
		fk, ok := idx[k]
		if !ok {
			fk = &ForeignKey{
				Name: name, Direction: dir, Schema: Ident{Name: ts}, Table: Ident{Name: tn},
				RefSchema: Ident{Name: rs}, RefTable: Ident{Name: rt}, OnUpdate: upd, OnDelete: del,
			}
			idx[k] = fk
			keys = append(keys, fk)
		}
		if len(fk.Columns) < MaxKeyColumns {
			fk.Columns = append(fk.Columns, Ident{Name: col})
			fk.RefColumns = append(fk.RefColumns, Ident{Name: rc})
		}
		return nil
	})
	if err != nil {
		return false, err
	}
	for _, fk := range keys {
		if dir == FKOutgoing {
			d.ForeignKeys = append(d.ForeignKeys, *fk)
		} else {
			d.ReferencedBy = append(d.ReferencedBy, *fk)
		}
	}
	return denied, nil
}

// ReadDDL returns SHOW CREATE TABLE (or VIEW). The statement cannot take bound
// parameters, so the object is first looked up through bound ones, and the
// names are then written backtick-quoted with every backtick doubled.
func (h *myHandle) ReadDDL(ctx context.Context, schema, table string) (*DDL, error) {
	t, err := h.lookup(ctx, schema, table)
	if err != nil {
		return nil, err
	}
	verb := "SHOW CREATE TABLE "
	if t.kind == KindView {
		verb = "SHOW CREATE VIEW "
	}
	var text string
	denied, err := h.myRows(ctx, verb+quoteMy(schema)+"."+quoteMy(table), nil, func(r *sql.Rows) error {
		cols, colErr := r.Columns()
		if colErr != nil {
			return wrapScan(colErr)
		}
		vals := make([]sql.NullString, len(cols))
		dest := make([]any, len(cols))
		for i := range vals {
			dest[i] = &vals[i]
		}
		if scanErr := r.Scan(dest...); scanErr != nil {
			return wrapScan(scanErr)
		}
		if len(vals) > 1 {
			text = vals[1].String
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	out := &DDL{Text: text}
	if denied {
		out.Warnings = append(out.Warnings, Warning{Code: WarnPermissionDenied, Schema: schema, Object: table})
	}
	return out, nil
}

var _ Catalog = (*myHandle)(nil)
