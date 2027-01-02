//! Result export types, constants, pre-spend validation, and public `Database` entry points
//! (`register_export_grant`, `export_result`).
//!
//! `Debug` implementations omit paths, tokens, SQL, and table/schema names so sensitive data never
//! reaches logs or debug output (DB-20).

mod format;
mod format_escape;
mod grant;
mod path;
mod writer;

use std::fmt;
use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::{split, Dialect, Kind};

use crate::model::MAX_IDENT_BYTES;
use crate::session::MAX_SQL_BYTES;

pub(crate) use format::ExportFormatter;
#[cfg(test)]
pub(crate) use format_escape::{is_decimal, neutralize};
pub(crate) use grant::ExportGrants;
pub use grant::{EXPORT_GRANT_TTL, MAX_EXPORT_GRANTS};
pub(crate) use path::{resolve_export_path, ExportTarget};
pub(crate) use writer::BlockingExportWriter;

/// Maximum exported file size (4 GiB).
pub const MAX_EXPORT_BYTES: i64 = 4 << 30;
/// Maximum single cell size in bytes for export (16 MiB).
pub const MAX_EXPORT_CELL_BYTES: usize = 16 << 20;
/// Maximum PostgreSQL `DataRow` frame body accepted during export (64 MiB).
pub const MAX_EXPORT_ROW_FRAME_BYTES: usize = 64 << 20;

/// Output file format for `ExportResult`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Unspecified,
    Csv,
    Tsv,
    Json,
    Markdown,
    Sql,
}

/// Input to [`crate::Database::register_export_grant`]. `Debug` omits `path`.
pub struct ExportGrantInput {
    pub session_id: String,
    pub workspace_id: String,
    pub owner: String,
    pub path: String,
    pub overwrite_allowed: bool,
}

impl fmt::Debug for ExportGrantInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportGrantInput")
            .field("session_id", &self.session_id)
            .field("workspace_id", &self.workspace_id)
            .field("overwrite_allowed", &self.overwrite_allowed)
            .finish_non_exhaustive()
    }
}

/// Returned by [`crate::Database::register_export_grant`]. `Debug` omits `token`.
pub struct ExportGrant {
    pub token: String,
    pub expires_at: SystemTime,
    pub exists: bool,
}

impl fmt::Debug for ExportGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportGrant").field("expires_at", &self.expires_at).field("exists", &self.exists).finish_non_exhaustive()
    }
}

/// Input to [`crate::Database::export_result`]. `Debug` omits `sql`, `grant_token`, `schema`, and `table`.
pub struct ExportInput {
    pub session_id: String,
    pub workspace_id: String,
    pub sql: String,
    pub format: ExportFormat,
    pub grant_token: String,
    pub owner: String,
    pub overwrite: bool,
    pub omit_header: bool,
    pub schema: String,
    pub table: String,
}

impl fmt::Debug for ExportInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportInput")
            .field("session_id", &self.session_id)
            .field("workspace_id", &self.workspace_id)
            .field("sql_len", &self.sql.len())
            .field("format", &self.format)
            .field("overwrite", &self.overwrite)
            .field("omit_header", &self.omit_header)
            .finish_non_exhaustive()
    }
}

/// Output of [`crate::Database::export_result`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportOutput {
    pub rows: i64,
    pub bytes: i64,
}

/// Validates export request fields before the grant is spent.
///
/// Returns the classified single read statement text and, for SQL INSERT exports, the identifier
/// parts (`[table]` or `[schema, table]`).
pub(crate) fn check_export(input: &ExportInput) -> Result<(String, Vec<String>), Error> {
    if input.sql.len() > MAX_SQL_BYTES {
        return Err(Error::new(Code::DatabaseSQLTooLarge, "the SQL is too large"));
    }
    let stmts = split(&input.sql, Dialect::Postgres);
    if stmts.len() != 1 || stmts[0].kind != Kind::Read {
        return Err(Error::new(Code::DatabaseExportInvalid, "an export needs exactly one read statement"));
    }
    if input.format == ExportFormat::Unspecified {
        return Err(Error::new(Code::DatabaseExportInvalid, "the export format is not supported"));
    }
    if input.omit_header && !matches!(input.format, ExportFormat::Csv | ExportFormat::Tsv) {
        return Err(Error::new(Code::DatabaseExportInvalid, "only a CSV or TSV export can leave out the header"));
    }
    let table_parts = if input.format == ExportFormat::Sql { validate_table_parts(&input.schema, &input.table)? } else { Vec::new() };
    Ok((stmts[0].text.to_owned(), table_parts))
}

fn validate_table_parts(schema: &str, table: &str) -> Result<Vec<String>, Error> {
    if table.is_empty()
        || table.len() > MAX_IDENT_BYTES
        || table.as_bytes().contains(&0)
        || schema.len() > MAX_IDENT_BYTES
        || schema.as_bytes().contains(&0)
    {
        return Err(Error::new(Code::DatabaseExportInvalid, "an SQL export needs a table name"));
    }
    if schema.is_empty() {
        Ok(vec![table.to_owned()])
    } else {
        Ok(vec![schema.to_owned(), table.to_owned()])
    }
}
