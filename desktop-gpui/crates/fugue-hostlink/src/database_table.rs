//! Plain domain types for the table workbench (FUG-531): typed cells, query results, foreign-key jumps,
//! and row counts. Schema metadata types live in `database_schema.rs`.
//!
//! What to keep:
//! - Everything from a database server is untrusted text.
//! - Types carrying cell values, filters, or server messages use redacted `Debug` so no data reaches logs.

use super::pb::database as pb;
use super::redacted::redacted_debug;
use super::workspace_config::clip;

const MAX_STATEMENT_ERROR_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DbValueKind {
    Null,
    Bool,
    Int,
    BigInt,
    Decimal,
    Float,
    Text,
    Binary,
    Date,
    Time,
    Timestamp,
    Json,
    Other,
    #[default]
    Unknown,
}

impl DbValueKind {
    fn from_wire(v: i32) -> Self {
        match pb::DbValueKind::try_from(v) {
            Ok(pb::DbValueKind::Null) => Self::Null,
            Ok(pb::DbValueKind::Bool) => Self::Bool,
            Ok(pb::DbValueKind::Int) => Self::Int,
            Ok(pb::DbValueKind::BigInt) => Self::BigInt,
            Ok(pb::DbValueKind::Decimal) => Self::Decimal,
            Ok(pb::DbValueKind::Float) => Self::Float,
            Ok(pb::DbValueKind::Text) => Self::Text,
            Ok(pb::DbValueKind::Binary) => Self::Binary,
            Ok(pb::DbValueKind::Date) => Self::Date,
            Ok(pb::DbValueKind::Time) => Self::Time,
            Ok(pb::DbValueKind::Timestamp) => Self::Timestamp,
            Ok(pb::DbValueKind::Json) => Self::Json,
            Ok(pb::DbValueKind::Other) => Self::Other,
            _ => Self::Unknown,
        }
    }

    fn wire(self) -> i32 {
        match self {
            Self::Null => pb::DbValueKind::Null as i32,
            Self::Bool => pb::DbValueKind::Bool as i32,
            Self::Int => pb::DbValueKind::Int as i32,
            Self::BigInt => pb::DbValueKind::BigInt as i32,
            Self::Decimal => pb::DbValueKind::Decimal as i32,
            Self::Float => pb::DbValueKind::Float as i32,
            Self::Text => pb::DbValueKind::Text as i32,
            Self::Binary => pb::DbValueKind::Binary as i32,
            Self::Date => pb::DbValueKind::Date as i32,
            Self::Time => pb::DbValueKind::Time as i32,
            Self::Timestamp => pb::DbValueKind::Timestamp as i32,
            Self::Json => pb::DbValueKind::Json as i32,
            Self::Other => pb::DbValueKind::Other as i32,
            Self::Unknown => pb::DbValueKind::Unspecified as i32,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbValue {
    pub kind: DbValueKind,
    pub bool_value: bool,
    pub int_value: i64,
    pub text: String,
    pub length: i64,
    pub truncated: bool,
}

redacted_debug!(DbValue, "DbValue", kind, length, truncated);

impl From<pb::DbValue> for DbValue {
    fn from(v: pb::DbValue) -> Self {
        Self {
            kind: DbValueKind::from_wire(v.kind),
            bool_value: v.bool_value,
            int_value: v.int_value,
            text: v.text,
            length: v.length,
            truncated: v.truncated,
        }
    }
}

impl From<DbValue> for pb::DbValue {
    fn from(v: DbValue) -> Self {
        Self {
            kind: v.kind.wire(),
            bool_value: v.bool_value,
            int_value: v.int_value,
            text: v.text,
            length: v.length,
            truncated: v.truncated,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbResultColumn {
    pub name: String,
    pub type_name: String,
    pub nullable: Option<bool>,
    pub source_schema: String,
    pub source_table: String,
    pub source_column: String,
}

impl From<pb::DbResultColumn> for DbResultColumn {
    fn from(c: pb::DbResultColumn) -> Self {
        Self {
            name: c.name,
            type_name: c.type_name,
            nullable: c.nullable,
            source_schema: c.source_schema,
            source_table: c.source_table,
            source_column: c.source_column,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbRow {
    pub cells: Vec<DbValue>,
}

impl std::fmt::Debug for DbRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbRow").field("cells_len", &self.cells.len()).finish_non_exhaustive()
    }
}

impl From<pb::DbRow> for DbRow {
    fn from(r: pb::DbRow) -> Self {
        Self { cells: r.cells.into_iter().map(Into::into).collect() }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbStatementError {
    pub error_code: String,
    pub sql_state: String,
    /// Untrusted server text, clipped and drawn as plain text only.
    pub message: String,
    pub position: u32,
}

redacted_debug!(DbStatementError, "DbStatementError", error_code, sql_state, position);

impl From<pb::DbStatementError> for DbStatementError {
    fn from(e: pb::DbStatementError) -> Self {
        Self { error_code: e.error_code, sql_state: e.sql_state, message: clip(e.message, MAX_STATEMENT_ERROR_BYTES), position: e.position }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbResult {
    pub index: u32,
    pub warnings: Vec<String>,
    pub columns: Vec<DbResultColumn>,
    pub rows: Vec<DbRow>,
    pub has_more: bool,
    pub cut: bool,
    pub rows_affected: i64,
    pub has_rows_affected: bool,
    pub duration_ms: i64,
    pub notices: Vec<String>,
    pub error: Option<DbStatementError>,
}

impl std::fmt::Debug for DbResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbResult")
            .field("columns_len", &self.columns.len())
            .field("rows_len", &self.rows.len())
            .field("has_more", &self.has_more)
            .field("cut", &self.cut)
            .field("duration_ms", &self.duration_ms)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl From<pb::DbResult> for DbResult {
    fn from(r: pb::DbResult) -> Self {
        Self {
            index: r.index,
            warnings: r.warnings,
            columns: r.columns.into_iter().map(Into::into).collect(),
            rows: r.rows.into_iter().map(Into::into).collect(),
            has_more: r.has_more,
            cut: r.cut,
            rows_affected: r.rows_affected,
            has_rows_affected: r.has_rows_affected,
            duration_ms: r.duration_ms,
            notices: r.notices,
            error: r.error.map(Into::into),
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbFkJump {
    pub source_schema: String,
    pub source_table: String,
    pub foreign_key: String,
    pub values: Vec<DbValue>,
}

impl std::fmt::Debug for DbFkJump {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbFkJump").field("values_len", &self.values.len()).finish_non_exhaustive()
    }
}

impl From<DbFkJump> for pb::DbFkJump {
    fn from(j: DbFkJump) -> Self {
        Self {
            source_schema: j.source_schema,
            source_table: j.source_table,
            foreign_key: j.foreign_key,
            values: j.values.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbBrowseRequest {
    pub session_id: String,
    pub schema: String,
    pub table: String,
    pub filter: String,
    pub sort_column_index: Option<u32>,
    pub sort_desc: bool,
    pub page_rows: u32,
    pub acknowledged_warning: bool,
    pub fk_jump: Option<DbFkJump>,
}

impl std::fmt::Debug for DbBrowseRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbBrowseRequest")
            .field("filter_len", &self.filter.len())
            .field("sort_column_index", &self.sort_column_index)
            .field("sort_desc", &self.sort_desc)
            .field("page_rows", &self.page_rows)
            .field("acknowledged_warning", &self.acknowledged_warning)
            .field("has_fk_jump", &self.fk_jump.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbBrowseResponse {
    pub query_id: String,
    pub result: DbResult,
    /// The condition that ran: the user's or the one built from a foreign key. Never logged.
    pub applied_filter: String,
    pub no_backslash_escapes: bool,
}

redacted_debug!(DbBrowseResponse, "DbBrowseResponse", query_id, no_backslash_escapes);

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbCountResult {
    pub rows: i64,
    pub error: Option<DbStatementError>,
}

redacted_debug!(DbCountResult, "DbCountResult", rows, error);
