//! Batched `CompletionSnapshot` reads with per-schema caching and strict column/byte caps.
//!
//! Fetches all uncached schemas in a single `READ ONLY` transaction using bound `text[]`
//! parameters so even 20+ uncached schemas stay well within the 8-round-trip budget. Never caches
//! a schema whose read was cut by a cap, and never emits a table with part of its columns.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};

use super::cache::{CachedColumns, ColumnRef};
use super::model::{
    Ident, ObjectKind, Warning, MAX_CACHED_ITEM_BYTES, MAX_CATALOG_COMMENT_BYTES, WARN_NOT_VISIBLE, WARN_PERMISSION_DENIED, WARN_TRUNCATED,
};
use super::text::{catalog_ident, catalog_text, check_names, display_name};
use super::{CatalogOp, CatalogVal};
use crate::model::MAX_FILTER_ENTRIES;
use crate::pg::params::{PgCatalogErr, PgTx, RawRow};
use crate::service::Database;

/// Maximum columns returned by `CompletionSnapshot`.
pub const MAX_COMPLETION_COLUMNS: usize = 20_000;
/// Maximum estimated wire bytes returned by `CompletionSnapshot` (2 MiB).
pub const MAX_COMPLETION_BYTES: usize = 2 << 20;

const ROW_OVERHEAD: usize = 16;

pub(crate) const PG_SCHEMAS_USABLE_BATCH_SQL: &str = "\
SELECT n.nspname::text, pg_catalog.has_schema_privilege(n.oid, 'USAGE') \
FROM pg_catalog.pg_namespace n WHERE n.nspname = ANY($1::text[])";

pub(crate) const PG_COLUMNS_BATCH_SQL: &str = "\
SELECT n.nspname::text, c.relname::text, c.relkind::text, a.attname::text, \
pg_catalog.left(pg_catalog.format_type(a.atttypid, a.atttypmod), $3::int) \
FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid \
WHERE n.nspname = ANY($1::text[]) AND c.relkind IN ('r', 'p', 'v', 'm', 'f') \
AND a.attnum > 0 AND NOT a.attisdropped \
ORDER BY n.nspname, c.relname, a.attnum LIMIT $2::bigint";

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

/// Formats string slices as a PostgreSQL text-array literal with every element double-quoted and
/// `\` / `"` escaped. Always sent as a bound `$1::text[]` parameter, never interpolated SQL.
pub(crate) fn format_pg_text_array(items: &[&str]) -> String {
    let mut out = String::from("{");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push('"');
        for c in item.chars() {
            if c == '\\' || c == '"' {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
    }
    out.push('}');
    out
}

pub(crate) struct RawBatchColumns {
    pub(crate) by_schema: HashMap<String, CachedColumns>,
    pub(crate) truncated: bool,
}

fn col_bytes(row: &RawRow, idx: usize) -> Vec<u8> {
    row.get(idx).and_then(Clone::clone).unwrap_or_default()
}

fn col_str(row: &RawRow, idx: usize) -> &str {
    row.get(idx).and_then(Option::as_deref).and_then(|b| std::str::from_utf8(b).ok()).unwrap_or("")
}

fn rel_kind(code: &str) -> ObjectKind {
    match code {
        "v" => ObjectKind::View,
        "m" => ObjectKind::MaterializedView,
        "S" => ObjectKind::Sequence,
        _ => ObjectKind::Table,
    }
}

fn column_set_size(set: &CachedColumns) -> usize {
    let refs: usize = set.refs.iter().map(|r| r.table.len() + r.column.len() + r.col_type.len() + 64).sum();
    let warns: usize = set.warnings.iter().map(|w| w.code.len() + w.schema.len() + w.object.len() + 64).sum();
    refs + warns
}

/// Fetches usability and columns for all `schemas` in a single `READ ONLY` transaction (2 queries).
pub(crate) async fn read_columns_batch(tx: &mut PgTx<'_>, schemas: &[String]) -> Result<RawBatchColumns, PgCatalogErr> {
    let refs: Vec<&str> = schemas.iter().map(String::as_str).collect();
    let arr = format_pg_text_array(&refs);
    let usable_rows = tx.query_params(PG_SCHEMAS_USABLE_BATCH_SQL, &[&arr], schemas.len()).await?;
    let mut usable_map: HashMap<String, bool> = HashMap::with_capacity(usable_rows.len());
    for r in usable_rows {
        let name = String::from_utf8_lossy(&col_bytes(&r, 0)).into_owned();
        usable_map.insert(name, col_str(&r, 1) == "t");
    }

    let mut by_schema: HashMap<String, CachedColumns> = HashMap::with_capacity(schemas.len());
    let mut readable: Vec<&str> = Vec::with_capacity(schemas.len());
    for s in schemas {
        let entry = by_schema.entry(s.clone()).or_default();
        match usable_map.get(s.as_str()).copied() {
            None => entry.warnings.push(Warning { code: WARN_NOT_VISIBLE.to_owned(), schema: display_name(s), object: String::new() }),
            Some(false) => {
                entry.warnings.push(Warning { code: WARN_PERMISSION_DENIED.to_owned(), schema: display_name(s), object: String::new() });
            }
            Some(true) => readable.push(s.as_str()),
        }
    }

    if readable.is_empty() {
        return Ok(RawBatchColumns { by_schema, truncated: false });
    }
    let read_arr = format_pg_text_array(&readable);
    let limit = (MAX_COMPLETION_COLUMNS + 1).to_string();
    let type_cap = (MAX_CATALOG_COMMENT_BYTES + 1).to_string();
    let mut truncated = false;
    match tx.query_optional(PG_COLUMNS_BATCH_SQL, &[&read_arr, &limit, &type_cap], MAX_COMPLETION_COLUMNS + 1).await? {
        Some(rows) => {
            if rows.len() > MAX_COMPLETION_COLUMNS {
                truncated = true;
            }
            let overflow_key = if truncated { rows.get(MAX_COMPLETION_COLUMNS).map(|r| (col_bytes(r, 0), col_bytes(r, 1))) } else { None };
            for r in rows.into_iter().take(MAX_COMPLETION_COLUMNS) {
                let sbytes = col_bytes(&r, 0);
                let tbytes = col_bytes(&r, 1);
                if overflow_key.as_ref().is_some_and(|(os, ot)| os == &sbytes && ot == &tbytes) {
                    continue;
                }
                let sname = String::from_utf8_lossy(&sbytes).into_owned();
                let (col_type, _) = catalog_text(&col_bytes(&r, 4), MAX_CATALOG_COMMENT_BYTES);
                if let Some(entry) = by_schema.get_mut(&sname) {
                    entry.refs.push(ColumnRef { table: tbytes, kind: rel_kind(col_str(&r, 2)), column: col_bytes(&r, 3), col_type });
                }
            }
        }
        None => {
            for s in readable {
                if let Some(entry) = by_schema.get_mut(s) {
                    entry.warnings.push(Warning {
                        code: WARN_PERMISSION_DENIED.to_owned(),
                        schema: display_name(s),
                        object: String::new(),
                    });
                }
            }
        }
    }
    Ok(RawBatchColumns { by_schema, truncated })
}

struct SnapshotBudget {
    columns: usize,
    bytes: usize,
}

impl SnapshotBudget {
    fn add_schema(&mut self, out: &mut Completion, schema: &str, refs: &[ColumnRef]) -> bool {
        let Some(sch_id) = catalog_ident(schema.as_bytes()) else { return true };
        let mut cs = CompletionSchema { name: sch_id, tables: Vec::new() };
        self.bytes = self.bytes.saturating_add(cs.name.name.len() + cs.name.display.len() + ROW_OVERHEAD);
        let mut complete = true;
        let mut i = 0;
        while i < refs.len() && complete {
            let mut j = i;
            while j < refs.len() && refs[j].table == refs[i].table {
                j += 1;
            }
            match self.build_table(&refs[i..j]) {
                Ok(Some(t)) => cs.tables.push(t),
                Ok(None) => {}
                Err(()) => complete = false,
            }
            i = j;
        }
        out.schemas.push(cs);
        complete
    }

    fn build_table(&mut self, refs: &[ColumnRef]) -> Result<Option<CompletionTable>, ()> {
        let Some(tname) = catalog_ident(&refs[0].table) else { return Ok(None) };
        let mut cols = 0usize;
        let mut bytes = tname.name.len() + tname.display.len() + ROW_OVERHEAD;
        let mut out_cols = Vec::with_capacity(refs.len());
        for r in refs {
            let Some(cname) = catalog_ident(&r.column) else { continue };
            bytes = bytes.saturating_add(cname.name.len() + cname.display.len() + r.col_type.len() + ROW_OVERHEAD);
            cols += 1;
            out_cols.push(CompletionColumn { name: cname, col_type: r.col_type.clone() });
        }
        if self.columns.saturating_add(cols) > MAX_COMPLETION_COLUMNS || self.bytes.saturating_add(bytes) > MAX_COMPLETION_BYTES {
            return Err(());
        }
        self.columns += cols;
        self.bytes += bytes;
        Ok(Some(CompletionTable { name: tname, kind: refs[0].kind, columns: out_cols }))
    }
}

impl Database {
    /// Returns tables and columns for completion across the chosen (or all shown, usable) schemas.
    pub async fn completion_snapshot(
        self: &Arc<Self>,
        id: &str,
        workspace_id: &str,
        database: &str,
        schemas: &[String],
    ) -> Result<Completion, Error> {
        if schemas.len() > MAX_FILTER_ENTRIES {
            return Err(Error::new(Code::InvalidArgument, "too many schemas"));
        }
        let name_refs: Vec<&str> = schemas.iter().map(String::as_str).collect();
        check_names(&name_refs)?;
        let (cc, effective_db) = self.catalog_for(id, workspace_id, database).await?;
        let mut warnings = Vec::new();
        let chosen = if !schemas.is_empty() {
            let mut seen = HashSet::new();
            let mut out = Vec::with_capacity(schemas.len());
            for s in schemas {
                if !seen.insert(s.as_str()) {
                    continue;
                }
                if cc.require_schema(&effective_db, s).is_err() {
                    warnings.push(Warning { code: WARN_NOT_VISIBLE.to_owned(), schema: display_name(s), object: String::new() });
                    continue;
                }
                out.push(s.clone());
            }
            out
        } else {
            let list = self.list_schemas(id, workspace_id, database, false).await?;
            warnings.extend(list.warnings);
            list.schemas.into_iter().filter(|s| s.accessible).map(|s| s.name.name).collect()
        };

        let mut cached: HashMap<String, Arc<CachedColumns>> = HashMap::new();
        let mut missing: Vec<String> = Vec::new();
        for s in &chosen {
            let key = cc.key(s);
            if let Some(hit) = self.catalog.read(&key, cc.lease.gen(), cc.rev, |e| e.columns.clone()) {
                cached.insert(s.clone(), hit);
            } else {
                missing.push(s.clone());
            }
        }

        let mut batch_truncated = false;
        if !missing.is_empty() {
            let CatalogVal::Columns(batch) = super::run_pg_tx(&cc.handle, &cc.lease, CatalogOp::ColumnsBatch(&missing)).await? else {
                return Err(super::catalog_error(Code::Internal, "unexpected catalog response"));
            };
            batch_truncated = batch.truncated;
            for (s, set) in batch.by_schema {
                let size = column_set_size(&set);
                let arc = Arc::new(set);
                // Never cache any schema from a batch that a cap cut, nor an oversized item.
                if !batch_truncated && arc.refs.len() <= MAX_COMPLETION_COLUMNS && size <= MAX_CACHED_ITEM_BYTES {
                    let key = cc.key(&s);
                    let to_store = Arc::clone(&arc);
                    self.catalog.store(key, cc.lease.gen(), cc.rev, cc.epoch, size, |entry, _| {
                        if entry.columns.is_some() {
                            return false;
                        }
                        entry.columns = Some(to_store);
                        true
                    });
                }
                cached.insert(s, arc);
            }
        }

        let mut out = Completion { schemas: Vec::new(), truncated: false, warnings };
        let mut budget = SnapshotBudget { columns: 0, bytes: 0 };
        for s in &chosen {
            let Some(set) = cached.get(s) else { continue };
            out.warnings.extend(set.warnings.iter().cloned());
            if !budget.add_schema(&mut out, s, &set.refs) {
                out.truncated = true;
                out.warnings.push(Warning { code: WARN_TRUNCATED.to_owned(), schema: display_name(s), object: String::new() });
                break;
            }
        }
        if batch_truncated && !out.truncated {
            out.truncated = true;
            out.warnings.push(Warning { code: WARN_TRUNCATED.to_owned(), schema: String::new(), object: String::new() });
        }
        Ok(out)
    }
}
