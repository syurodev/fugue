//! `BrowseTable`: catalog-quoted `SELECT *` with optional filter, sort, or parameterized FK jump.
//!
//! Identifiers always come from `describe_table` (never from request text). Foreign-key jump values
//! travel as extended-protocol text parameters so PostgreSQL infers each column type (DB-15), while
//! `applied_filter` and history hold the same condition rendered with single-quoted literals.

use std::fmt;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::{split, Dialect, Kind};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::catalog::{FkDirection, TableDescription};
use crate::model::Engine;
use crate::pg::value::{hex_nibble, DbValue, DbValueKind, BINARY_PREVIEW_BYTES};
use crate::service::Database;
use crate::session::{session_not_found, session_unimplemented, QueryResult, RunExtra, SessionCmd, SessionHandle};

/// Maximum rows read by `BrowseTable`; one extra row is requested to detect truncation.
pub const BROWSE_ROW_CAP: usize = 50_000;
/// Maximum byte length accepted for a `BrowseTable` or `CountRows` WHERE filter (64 KiB).
pub const MAX_FILTER_BYTES: usize = 64 << 10;

/// Foreign-key jump target for `BrowseTable` (DB-15).
/// `Debug` omits table/key names and values.
pub struct FkJump {
    pub source_schema: String,
    pub source_table: String,
    pub foreign_key: String,
    pub values: Vec<DbValue>,
}

impl fmt::Debug for FkJump {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FkJump").field("values_len", &self.values.len()).finish_non_exhaustive()
    }
}

/// Input to [`Database::browse_table`]. `Debug` omits `filter`, identifiers, and `fk_jump`.
pub struct BrowseInput {
    pub session_id: String,
    pub workspace_id: String,
    pub schema: String,
    pub table: String,
    pub filter: String,
    pub sort_column_index: Option<u32>,
    pub sort_desc: bool,
    pub page_rows: usize,
    pub acknowledged_warning: bool,
    pub fk_jump: Option<FkJump>,
}

impl fmt::Debug for BrowseInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowseInput")
            .field("session_id", &self.session_id)
            .field("filter_len", &self.filter.len())
            .field("sort_column_index", &self.sort_column_index)
            .field("sort_desc", &self.sort_desc)
            .field("page_rows", &self.page_rows)
            .field("acknowledged_warning", &self.acknowledged_warning)
            .field("has_fk_jump", &self.fk_jump.is_some())
            .finish_non_exhaustive()
    }
}

/// Output of [`Database::browse_table`]. `Debug` omits `applied_filter`.
pub struct BrowseOutput {
    pub query_id: String,
    pub result: QueryResult,
    pub applied_filter: String,
    pub no_backslash_escapes: bool,
}

impl fmt::Debug for BrowseOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowseOutput")
            .field("query_id", &self.query_id)
            .field("applied_filter_len", &self.applied_filter.len())
            .field("no_backslash_escapes", &self.no_backslash_escapes)
            .finish_non_exhaustive()
    }
}

pub(crate) fn err_untrusted() -> Error {
    Error::new(
        Code::DatabaseInvalidFilter,
        "the session's character set is not UTF-8, so the statement cannot be checked; run SET client_encoding = 'UTF8' first",
    )
}

pub(crate) fn quote_pg_ident(ident: &str) -> String {
    let mut out = String::with_capacity(ident.len() + 2);
    out.push('"');
    for ch in ident.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

pub(crate) fn qualified_table(desc: &TableDescription) -> String {
    format!("{}.{}", quote_pg_ident(&desc.schema.name), quote_pg_ident(&desc.name.name))
}

/// Validates and trims a user-supplied WHERE condition.
pub(crate) fn validate_filter(filter: &str) -> Result<String, Error> {
    if filter.len() > MAX_FILTER_BYTES {
        return Err(Error::new(Code::DatabaseSQLTooLarge, "the filter is too large"));
    }
    let trimmed = filter.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if split(trimmed, Dialect::Postgres).len() != 1 {
        return Err(Error::new(Code::DatabaseInvalidFilter, "the filter must be one condition, not several statements"));
    }
    Ok(trimmed.to_owned())
}

/// Wraps a filter; the trailing newline ends a line comment so it cannot swallow `)`.
pub(crate) fn where_clause(filter: &str) -> String {
    if filter.is_empty() {
        String::new()
    } else {
        format!(" WHERE ({filter}\n)")
    }
}

/// Final guard ensuring the built SQL is exactly one `Read` statement.
pub(crate) fn check_browse_sql(sql: &str) -> Result<(), Error> {
    let stmts = split(sql, Dialect::Postgres);
    if stmts.len() != 1 || stmts[0].kind != Kind::Read {
        return Err(Error::new(Code::DatabaseInvalidFilter, "the filter must be one condition, not several statements"));
    }
    Ok(())
}

fn bad_fk(msg: &'static str) -> Error {
    Error::new(Code::InvalidArgument, msg)
}

fn param_text_of(val: &DbValue) -> Result<String, Error> {
    if val.kind == DbValueKind::Null || val.truncated {
        return Err(bad_fk("a key value is null or was cut"));
    }
    if val.kind == DbValueKind::Binary {
        let ok_len = usize::try_from(val.length).is_ok_and(|n| n <= BINARY_PREVIEW_BYTES);
        if !ok_len {
            return Err(bad_fk("a key value is null or was cut"));
        }
        if val.text.as_bytes().contains(&0) {
            return Err(bad_fk("a key value contains a NUL byte"));
        }
        if !val.text.len().is_multiple_of(2) || !val.text.bytes().all(|b| hex_nibble(b).is_some()) {
            return Err(bad_fk("a binary key value is not hex"));
        }
        return Ok(format!("\\x{}", val.text));
    }
    if val.text.as_bytes().contains(&0) {
        return Err(bad_fk("a key value contains a NUL byte"));
    }
    let text = match val.kind {
        DbValueKind::Bool => if val.bool_value { "true" } else { "false" }.to_owned(),
        DbValueKind::Int => val.int_value.to_string(),
        _ => val.text.clone(),
    };
    Ok(text)
}

impl Database {
    async fn resolve_fk_jump(
        self: &Arc<Self>,
        handle: &SessionHandle,
        workspace_id: &str,
        desc: &TableDescription,
        fk: &FkJump,
    ) -> Result<(String, String, Vec<String>), Error> {
        let src = self.describe_table(&handle.conn_id, workspace_id, &handle.database, &fk.source_schema, &fk.source_table).await?;
        let key = src
            .foreign_keys
            .iter()
            .find(|k| k.name == fk.foreign_key && k.direction == FkDirection::Outgoing)
            .ok_or_else(|| bad_fk("the foreign key does not lead to this table"))?;
        if key.ref_schema.name != desc.schema.name
            || key.ref_table.name != desc.name.name
            || key.ref_columns.is_empty()
            || key.ref_columns.len() != fk.values.len()
        {
            return Err(bad_fk("the foreign key does not lead to this table"));
        }

        let mut param_parts = Vec::with_capacity(key.ref_columns.len());
        let mut display_parts = Vec::with_capacity(key.ref_columns.len());
        let mut params = Vec::with_capacity(key.ref_columns.len());
        for (idx, (col, val)) in key.ref_columns.iter().zip(fk.values.iter()).enumerate() {
            let text = param_text_of(val)?;
            let ident = quote_pg_ident(&col.name);
            param_parts.push(format!("{ident} = ${}", idx + 1));
            display_parts.push(format!("{ident} = '{}'", text.replace('\'', "''")));
            params.push(text);
        }
        Ok((param_parts.join(" AND "), display_parts.join(" AND "), params))
    }

    /// Browses a PostgreSQL table through the session as a `RunQuery` cursor.
    pub async fn browse_table(self: &Arc<Self>, input: BrowseInput) -> Result<BrowseOutput, Error> {
        let _epoch = self.require_unlocked()?;
        let (handle, conn) = self.resolve_session(&input.session_id, &input.workspace_id).await?;
        if conn.engine != Engine::Postgres {
            return Err(session_unimplemented("MySQL table browsing is not yet implemented"));
        }
        let desc = self.describe_table(&handle.conn_id, &input.workspace_id, &handle.database, &input.schema, &input.table).await?;
        let order_by = match input.sort_column_index {
            Some(idx) => {
                let col = usize::try_from(idx)
                    .ok()
                    .and_then(|i| desc.columns.get(i))
                    .ok_or_else(|| bad_fk("the sort column is not a column of the table"))?;
                let dir = if input.sort_desc { " DESC" } else { "" };
                format!(" ORDER BY {}{dir}", quote_pg_ident(&col.name.name))
            }
            None => String::new(),
        };
        let table = qualified_table(&desc);
        let limit = BROWSE_ROW_CAP + 1;
        let (sql, applied_filter, params, history_sql) = match input.fk_jump {
            Some(fk) => {
                let (param_cond, display_cond, params) = self.resolve_fk_jump(&handle, &input.workspace_id, &desc, &fk).await?;
                let sql = format!("SELECT * FROM {table}{}{order_by} LIMIT {limit}", where_clause(&param_cond));
                let history = format!("SELECT * FROM {table}{}{order_by} LIMIT {limit}", where_clause(&display_cond));
                (sql, display_cond, params, Some(history))
            }
            None => {
                let filter = validate_filter(&input.filter)?;
                let sql = format!("SELECT * FROM {table}{}{order_by} LIMIT {limit}", where_clause(&filter));
                (sql, filter, Vec::new(), None)
            }
        };
        check_browse_sql(&sql)?;

        let caller_cancel = CancellationToken::new();
        let _drop_guard = caller_cancel.clone().drop_guard();
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = SessionCmd::RunQuery {
            conn: Box::new(conn),
            page_rows: input.page_rows,
            acknowledged_warning: input.acknowledged_warning,
            sql,
            extra: RunExtra { require_trusted: true, params, history_sql },
            caller_cancel,
            reply: reply_tx,
        };
        if handle.tx.send(cmd).is_err() {
            return Err(session_not_found());
        }
        let out = reply_rx.await.map_err(|_| session_not_found())??;
        let result = out.results.into_iter().next().ok_or_else(|| Error::new(Code::Internal, "the browse produced no result"))?;
        Ok(BrowseOutput { query_id: out.query_id, result, applied_filter, no_backslash_escapes: false })
    }
}
