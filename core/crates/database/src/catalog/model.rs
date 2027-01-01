//! Public data types, limits, and error markers for schema introspection.
//!
//! Server-supplied names and comments are untrusted; `Debug` implementations omit them so
//! untrusted server text never leaks into logs or debug output.

use std::error::Error as StdError;
use std::fmt;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};

/// Maximum schemas returned by `ListSchemas`.
pub const MAX_SCHEMAS: usize = 2_000;
/// Maximum objects returned by `ListObjects` for one schema.
pub const MAX_OBJECTS: usize = 20_000;
/// Maximum columns returned by `DescribeTable`.
pub const MAX_TABLE_COLUMNS: usize = 2_000;
/// Maximum indexes, unique keys, or foreign keys (per direction) returned by `DescribeTable`.
pub const MAX_TABLE_INDEXES: usize = 256;
/// Maximum columns in one key, index, or foreign key.
pub const MAX_KEY_COLUMNS: usize = 64;
/// Maximum byte length of a schema, table, or column identifier.
pub const MAX_CATALOG_NAME_BYTES: usize = 1_024;
/// Maximum byte length of a comment, default expression, type name, or index definition.
pub const MAX_CATALOG_COMMENT_BYTES: usize = 4_096;
/// Maximum estimated wire byte size of a single catalog response (8 MiB).
pub const MAX_CATALOG_RESPONSE_BYTES: usize = 8 << 20;
/// Maximum entries held in the catalog cache.
pub const MAX_CATALOG_CACHE_ENTRIES: usize = 512;
/// Maximum estimated bytes held by the catalog cache (64 MiB).
pub const MAX_CATALOG_CACHE_BYTES: usize = 64 << 20;
/// Maximum estimated bytes of one cached item (8 MiB).
pub const MAX_CACHED_ITEM_BYTES: usize = 8 << 20;
/// Maximum described tables kept per cached schema entry.
pub const MAX_CACHED_TABLES: usize = 1_024;
/// Outer wall-clock bound for a catalog read (gives PG's 5s lock / 30s statement timeouts priority).
pub const CATALOG_OUTER_TIMEOUT: Duration = Duration::from_secs(35);

/// Warning code: role lacks USAGE or catalog privilege.
pub const WARN_PERMISSION_DENIED: &str = "permission_denied";
/// Warning code: schema does not exist or is not visible.
pub const WARN_NOT_VISIBLE: &str = "not_visible";
/// Warning code: a list, text, key column list, or response byte budget hit its cap.
pub const WARN_TRUNCATED: &str = "truncated";
/// Warning code: a server name was empty, invalid UTF-8, held NUL, or exceeded 1 KiB.
pub const WARN_SKIPPED_NAME: &str = "skipped_name";

pub(crate) const GENERATED_STORED: &str = "stored";
pub(crate) const GENERATED_VIRTUAL: &str = "virtual";
pub(crate) const GENERATED_IDENTITY_ALWAYS: &str = "identity_always";
pub(crate) const GENERATED_IDENTITY_DEFAULT: &str = "identity_default";

/// Headroom reserved within [`MAX_CATALOG_RESPONSE_BYTES`] for envelope and warning entries.
pub(crate) const RESPONSE_WARNING_HEADROOM: usize = 4 * 1024;

#[derive(Debug)]
struct CatalogUnimplemented;

impl fmt::Display for CatalogUnimplemented {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not yet implemented")
    }
}

impl StdError for CatalogUnimplemented {}

pub(crate) fn catalog_unimplemented(message: &'static str) -> Error {
    Error::wrap(Code::FailedPrecondition, message, CatalogUnimplemented)
}

/// Returns true when `err` should be answered as RPC `unimplemented`.
pub fn is_catalog_unimplemented(err: &Error) -> bool {
    err.source().is_some_and(|src| src.is::<CatalogUnimplemented>())
}

/// An identifier sent by the server: `name` is exact, `display` escapes hidden characters.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Ident {
    pub name: String,
    pub display: String,
}

impl fmt::Debug for Ident {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ident").field("name_len", &self.name.len()).field("display_len", &self.display.len()).finish()
    }
}

/// A partial-result warning. Contains only Fugue's codes and display-form names.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Warning {
    pub code: String,
    pub schema: String,
    pub object: String,
}

impl fmt::Debug for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Warning")
            .field("code", &self.code)
            .field("schema_len", &self.schema.len())
            .field("object_len", &self.object.len())
            .finish()
    }
}

/// One schema entry returned by `ListSchemas`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SchemaInfo {
    pub name: Ident,
    pub comment: String,
    pub accessible: bool,
    pub(crate) comment_truncated: bool,
}

impl fmt::Debug for SchemaInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SchemaInfo").field("name", &self.name).field("accessible", &self.accessible).finish_non_exhaustive()
    }
}

/// Result of `ListSchemas`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SchemaList {
    pub schemas: Vec<SchemaInfo>,
    pub warnings: Vec<Warning>,
    pub database: String,
}

impl fmt::Debug for SchemaList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SchemaList")
            .field("schemas_len", &self.schemas.len())
            .field("warnings_len", &self.warnings.len())
            .field("database_len", &self.database.len())
            .finish()
    }
}

/// Kind of a schema object returned by `ListObjects` / `DescribeTable`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    Table,
    View,
    MaterializedView,
    Sequence,
    Function,
    Procedure,
}

/// One object entry returned by `ListObjects` (name and kind only).
#[derive(Clone, PartialEq, Eq)]
pub struct Object {
    pub name: Ident,
    pub kind: ObjectKind,
}

impl fmt::Debug for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Object").field("name", &self.name).field("kind", &self.kind).finish()
    }
}

/// Result of `ListObjects`.
#[derive(Clone, PartialEq, Eq)]
pub struct ObjectList {
    pub schema: Ident,
    pub objects: Vec<Object>,
    pub warnings: Vec<Warning>,
}

impl fmt::Debug for ObjectList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectList").field("objects_len", &self.objects.len()).field("warnings_len", &self.warnings.len()).finish()
    }
}

/// One column of a table, view, or materialized view.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Column {
    pub name: Ident,
    pub ordinal: u32,
    pub col_type: String,
    pub nullable: bool,
    pub default_expression: String,
    pub has_default: bool,
    pub generated: String,
    pub comment: String,
    pub sensitive: bool,
    pub(crate) default_truncated: bool,
    pub(crate) comment_truncated: bool,
}

impl fmt::Debug for Column {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Column")
            .field("ordinal", &self.ordinal)
            .field("nullable", &self.nullable)
            .field("sensitive", &self.sensitive)
            .finish_non_exhaustive()
    }
}

/// A primary or unique key constraint.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Key {
    pub name: String,
    pub columns: Vec<Ident>,
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Key").field("name_len", &self.name.len()).field("columns_len", &self.columns.len()).finish()
    }
}

/// One index on a table or materialized view.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Index {
    pub name: String,
    pub method: String,
    pub unique: bool,
    pub primary: bool,
    pub constraint: bool,
    pub columns: Vec<String>,
    pub definition: String,
    pub(crate) columns_truncated: Vec<bool>,
    pub(crate) definition_truncated: bool,
}

impl fmt::Debug for Index {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Index")
            .field("unique", &self.unique)
            .field("primary", &self.primary)
            .field("constraint", &self.constraint)
            .field("columns_len", &self.columns.len())
            .finish_non_exhaustive()
    }
}

/// Direction of a foreign key relative to the described table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FkDirection {
    Outgoing,
    Incoming,
}

/// One foreign key constraint.
#[derive(Clone, PartialEq, Eq)]
pub struct ForeignKey {
    pub name: String,
    pub direction: FkDirection,
    pub schema: Ident,
    pub table: Ident,
    pub columns: Vec<Ident>,
    pub ref_schema: Ident,
    pub ref_table: Ident,
    pub ref_columns: Vec<Ident>,
    pub on_update: String,
    pub on_delete: String,
}

impl fmt::Debug for ForeignKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForeignKey").field("direction", &self.direction).field("columns_len", &self.columns.len()).finish_non_exhaustive()
    }
}

/// Result of `DescribeTable`.
#[derive(Clone, PartialEq, Eq)]
pub struct TableDescription {
    pub schema: Ident,
    pub name: Ident,
    pub kind: ObjectKind,
    pub comment: String,
    pub columns: Vec<Column>,
    pub primary_key: Option<Key>,
    pub unique_keys: Vec<Key>,
    pub indexes: Vec<Index>,
    pub foreign_keys: Vec<ForeignKey>,
    pub referenced_by: Vec<ForeignKey>,
    pub estimated_rows: i64,
    pub warnings: Vec<Warning>,
    pub(crate) comment_truncated: bool,
}

impl Default for TableDescription {
    fn default() -> Self {
        Self {
            schema: Ident::default(),
            name: Ident::default(),
            kind: ObjectKind::Table,
            comment: String::new(),
            columns: Vec::new(),
            primary_key: None,
            unique_keys: Vec::new(),
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            referenced_by: Vec::new(),
            estimated_rows: 0,
            warnings: Vec::new(),
            comment_truncated: false,
        }
    }
}

impl fmt::Debug for TableDescription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TableDescription")
            .field("kind", &self.kind)
            .field("columns_len", &self.columns.len())
            .field("indexes_len", &self.indexes.len())
            .field("foreign_keys_len", &self.foreign_keys.len())
            .field("referenced_by_len", &self.referenced_by.len())
            .field("estimated_rows", &self.estimated_rows)
            .field("warnings_len", &self.warnings.len())
            .finish_non_exhaustive()
    }
}

/// One column in a completion snapshot. `Debug` omits server-supplied names and types.
#[derive(Clone, PartialEq, Eq)]
pub struct CompletionColumn {
    pub name: Ident,
    pub col_type: String,
}

impl fmt::Debug for CompletionColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompletionColumn").field("name", &self.name).field("type_len", &self.col_type.len()).finish()
    }
}

/// One table or view in a completion snapshot.
#[derive(Clone, PartialEq, Eq)]
pub struct CompletionTable {
    pub name: Ident,
    pub kind: ObjectKind,
    pub columns: Vec<CompletionColumn>,
}

impl fmt::Debug for CompletionTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompletionTable")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("cols_len", &self.columns.len())
            .finish()
    }
}

/// One schema in a completion snapshot.
#[derive(Clone, PartialEq, Eq)]
pub struct CompletionSchema {
    pub name: Ident,
    pub tables: Vec<CompletionTable>,
}

impl fmt::Debug for CompletionSchema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompletionSchema").field("name", &self.name).field("tables_len", &self.tables.len()).finish()
    }
}

/// Result of `CompletionSnapshot`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Completion {
    pub schemas: Vec<CompletionSchema>,
    pub truncated: bool,
    pub warnings: Vec<Warning>,
}

impl fmt::Debug for Completion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Completion")
            .field("schemas_len", &self.schemas.len())
            .field("truncated", &self.truncated)
            .field("warnings_len", &self.warnings.len())
            .finish()
    }
}
