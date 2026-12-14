package database

import "context"

// Limits on what a server may list during introspection (DB-15, database.mdx
// §8). The catalog is untrusted: a hostile or huge one must not make the host
// hold or send an unbounded amount.
const (
	// MaxSchemas is the most schemas ListSchemas returns.
	MaxSchemas = 2000
	// MaxObjects is the most objects ListObjects returns for one schema.
	MaxObjects = 20000
	// MaxTableColumns is the most columns DescribeTable returns.
	MaxTableColumns = 2000
	// MaxTableIndexes is the most indexes, and the most keys of one kind, that
	// DescribeTable returns.
	MaxTableIndexes = 256
	// MaxKeyColumns is the most columns of one key, index or foreign key.
	MaxKeyColumns = 64
	// MaxCatalogNameBytes is the longest schema, table or column name; a longer
	// one is skipped with a warning because a cut name could not be looked up.
	MaxCatalogNameBytes = 1024
	// MaxCatalogCommentBytes is the longest comment, default or definition.
	MaxCatalogCommentBytes = 4096
	// MaxDDLBytes is the longest DDL text TableDdl returns.
	MaxDDLBytes = 256 * 1024
	// MaxCompletionColumns and MaxCompletionBytes bound CompletionSnapshot.
	MaxCompletionColumns = 20000
	MaxCompletionBytes   = 2 << 20
	// maxCatalogCacheEntries bounds the cache of catalog reads.
	maxCatalogCacheEntries = 512
	// maxCatalogCacheBytes is the estimated size the cache may hold; maxCachedItemBytes
	// is the most one cached value may take, and a larger one is not cached.
	maxCatalogCacheBytes = 64 << 20
	maxCachedItemBytes   = 8 << 20
	// maxCachedTables bounds the described tables kept per schema entry.
	maxCachedTables = 1024
)

// Ident is a name the server sent. Name is exact (valid UTF-8, at most 1 KiB):
// it is the key a client sends back to describe the object, so quotes, ';',
// bidi characters and newlines are in it unchanged. Display is for showing: the
// control, bidi and other format characters are replaced by visible \u{...}
// escapes, so a name cannot spoof a layout.
type Ident struct {
	Name    string
	Display string
}

// Warning says what a partial result lacks. The text is Fugue's own: nothing a
// server said is in it.
type Warning struct {
	// Code is permission_denied, not_visible, truncated, skipped_name or
	// ddl_unsupported.
	Code string
	// Schema and Object say where; Object is empty for a whole schema.
	Schema string
	Object string
}

// Warning codes.
const (
	WarnPermissionDenied = "permission_denied"
	WarnNotVisible       = "not_visible"
	WarnTruncated        = "truncated"
	WarnSkippedName      = "skipped_name"
	// WarnDDLUnsupported means the DDL has clauses Fugue does not write, so no
	// text is returned rather than SQL that would differ from the object.
	WarnDDLUnsupported = "ddl_unsupported"
)

// SchemaInfo is one schema of the database.
type SchemaInfo struct {
	Name    Ident
	Comment string
	// Accessible is false when the role may not use the schema; its objects are
	// then not listed.
	Accessible bool
}

// SchemaList is the result of ListSchemas.
type SchemaList struct {
	Schemas  []SchemaInfo
	Warnings []Warning
	// Database is the name of the database the pool is connected to, so a
	// connection saved without one can label it. Empty when the driver has no
	// such level or the read failed.
	Database string
}

// ObjectKind is the kind of an object in a schema.
type ObjectKind string

// The object kinds ListObjects returns.
const (
	KindTable            ObjectKind = "table"
	KindView             ObjectKind = "view"
	KindMaterializedView ObjectKind = "materialized_view"
	KindSequence         ObjectKind = "sequence"
	KindFunction         ObjectKind = "function"
	KindProcedure        ObjectKind = "procedure"
)

// Object is one named object of a schema; names only.
type Object struct {
	Name Ident
	Kind ObjectKind
}

// ObjectList is the result of ListObjects.
type ObjectList struct {
	Schema   Ident
	Objects  []Object
	Warnings []Warning
}

// Column is one column of a table or view.
type Column struct {
	Name       Ident
	Ordinal    int
	Type       string
	Nullable   bool
	Default    string
	HasDefault bool
	// Generated is "", "stored" (generatedStored), "identity_always" or "identity_default".
	Generated string
	Comment   string
	// Sensitive is set when the connection's sensitive column patterns match.
	Sensitive bool
}

// generatedStored is the Column.Generated value of a stored generated column.
const generatedStored = "stored"

// Key is a primary or unique key.
type Key struct {
	Name    string
	Columns []Ident
}

// Index is one index.
type Index struct {
	Name    string
	Method  string
	Unique  bool
	Primary bool
	// Constraint is true when the index backs a primary key, unique or
	// exclusion constraint.
	Constraint bool
	// Columns are the key columns; an expression is shown as its text and is
	// not an identifier.
	Columns    []string
	Definition string
}

// FKDirection says which side of a foreign key the described table is.
type FKDirection string

// The directions of a foreign key relative to the described table.
const (
	FKOutgoing FKDirection = "outgoing"
	FKIncoming FKDirection = "incoming"
)

// ForeignKey is one foreign key. For an outgoing key Schema and Table are the
// described table and Ref* the table it points to; for an incoming key they are
// the table that holds the key and Ref* the described table.
type ForeignKey struct {
	Name       string
	Direction  FKDirection
	Schema     Ident
	Table      Ident
	Columns    []Ident
	RefSchema  Ident
	RefTable   Ident
	RefColumns []Ident
	OnUpdate   string
	OnDelete   string
}

// TableDescription is the result of DescribeTable.
type TableDescription struct {
	Schema Ident
	Name   Ident
	Kind   ObjectKind
	// Comment is the comment of the table itself.
	Comment      string
	Columns      []Column
	PrimaryKey   *Key
	UniqueKeys   []Key
	Indexes      []Index
	ForeignKeys  []ForeignKey
	ReferencedBy []ForeignKey
	// EstimatedRows is the server's estimate, or -1 when it has none.
	EstimatedRows int64
	Warnings      []Warning
}

// DDL is the result of TableDdl.
type DDL struct {
	Text string
	// HiddenCharacters is true when Text holds a control, bidi or other format
	// character, which is there because an identifier has it: the client must
	// show it visibly.
	HiddenCharacters bool
	Warnings         []Warning
}

// CompletionColumn is one column of the completion snapshot.
type CompletionColumn struct {
	Name Ident
	Type string
}

// CompletionTable is one table or view of the completion snapshot.
type CompletionTable struct {
	Name    Ident
	Kind    ObjectKind
	Columns []CompletionColumn
}

// CompletionSchema is one schema of the completion snapshot.
type CompletionSchema struct {
	Name   Ident
	Tables []CompletionTable
}

// Completion is the result of CompletionSnapshot.
type Completion struct {
	Schemas []CompletionSchema
	// Truncated is true when the column or byte cap stopped the snapshot.
	Truncated bool
	Warnings  []Warning
}

// ColumnRef is one column of one table, as the bulk read of a schema returns it.
type ColumnRef struct {
	Table  string
	Kind   ObjectKind
	Column string
	Type   string
}

// Catalog is implemented by a Handle that can read its server's catalog. Reads
// run on a pooled connection, never on a user's session, with bound parameters
// only (DB-15). A driver returns raw server data under its read limits; the
// service cleans, caps and caches it. A missing permission is a Warning, not an
// error.
type Catalog interface {
	// ReadSchemas lists the schemas that are not system schemas.
	ReadSchemas(ctx context.Context) (*SchemaList, error)
	// ReadObjects lists the objects of a schema.
	ReadObjects(ctx context.Context, schema string) (*ObjectList, error)
	// ReadTable describes a table, view or materialized view; the error is
	// errcode.NotFound when there is none.
	ReadTable(ctx context.Context, schema, table string) (*TableDescription, error)
	// ReadDDL reconstructs the DDL of a table, view or materialized view.
	ReadDDL(ctx context.Context, schema, table string) (*DDL, error)
	// ReadColumns lists the columns of every table and view of a schema.
	ReadColumns(ctx context.Context, schema string) ([]ColumnRef, []Warning, error)
}

// textBudget is the bytes a DDL may still take; spend reports false, and keeps
// over set, once one more part does not fit.
type textBudget struct {
	left int
	over bool
}

func (b *textBudget) spend(n int) bool {
	if n > b.left {
		b.over = true
		return false
	}
	b.left -= n
	return true
}
