//! Batched `CompletionSnapshot` reads with per-schema caching and strict column/byte caps.
//!
//! Fetches all uncached schemas in a single `READ ONLY` transaction using bound `text[]`
//! parameters so even 20+ uncached schemas stay well within the 8-round-trip budget. Never caches
//! a schema whose read was cut by a cap, and never emits a table with part of its columns.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};

use super::cache::{CachedColumns, ColumnRef};
pub use super::model::{Completion, CompletionColumn, CompletionSchema, CompletionTable};
use super::model::{
    ObjectKind, Warning, MAX_CACHED_ITEM_BYTES, MAX_CATALOG_COMMENT_BYTES, WARN_NOT_VISIBLE, WARN_PERMISSION_DENIED, WARN_SKIPPED_NAME,
    WARN_TRUNCATED,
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
LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
WHERE n.nspname = ANY($1::text[]) AND c.relkind IN ('r', 'p', 'v', 'm', 'f') \
ORDER BY n.nspname, c.relname, a.attnum NULLS FIRST LIMIT $2::bigint";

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
    pub(crate) unread_schemas: HashSet<String>,
    pub(crate) truncated: bool,
}

fn col_bytes(row: &RawRow, idx: usize) -> Vec<u8> {
    row.get(idx).and_then(Clone::clone).unwrap_or_default()
}

fn col_opt_bytes(row: &RawRow, idx: usize) -> Option<Vec<u8>> {
    row.get(idx).and_then(Clone::clone)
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
    let refs: usize = set.refs.iter().map(|r| r.table.len() + r.column.as_ref().map_or(0, Vec::len) + r.col_type.len() + 64).sum();
    let warns: usize = set.warnings.iter().map(|w| w.code.len() + w.schema.len() + w.object.len() + 64).sum();
    refs + warns
}

fn warn_schema(code: &str, schema: &str) -> Warning {
    Warning { code: code.to_owned(), schema: display_name(schema), object: String::new() }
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
            None => entry.warnings.push(warn_schema(WARN_NOT_VISIBLE, s)),
            Some(false) => entry.warnings.push(warn_schema(WARN_PERMISSION_DENIED, s)),
            Some(true) => readable.push(s.as_str()),
        }
    }

    if readable.is_empty() {
        return Ok(RawBatchColumns { by_schema, unread_schemas: HashSet::new(), truncated: false });
    }
    let read_arr = format_pg_text_array(&readable);
    let limit = (MAX_COMPLETION_COLUMNS + 1).to_string();
    let type_cap = (MAX_CATALOG_COMMENT_BYTES + 1).to_string();
    let mut truncated = false;
    let mut unread_schemas = HashSet::new();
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
                let column = col_opt_bytes(&r, 3);
                let col_type = if column.is_some() { catalog_text(&col_bytes(&r, 4), MAX_CATALOG_COMMENT_BYTES).0 } else { String::new() };
                if let Some(entry) = by_schema.get_mut(&sname) {
                    entry.refs.push(ColumnRef { table: tbytes, kind: rel_kind(col_str(&r, 2)), column, col_type });
                }
            }
            if let Some((os, _)) = overflow_key {
                // `pg_namespace.nspname` has type `name` (C collation = raw byte order).
                for s in &readable {
                    let is_after = s.as_bytes() > os.as_slice();
                    let empty_at_cutoff = s.as_bytes() == os.as_slice() && by_schema.get(*s).is_some_and(|e| e.refs.is_empty());
                    if is_after || empty_at_cutoff {
                        by_schema.remove(*s);
                        unread_schemas.insert((*s).to_owned());
                    } else if s.as_bytes() == os.as_slice() {
                        if let Some(entry) = by_schema.get_mut(*s) {
                            entry.warnings.push(warn_schema(WARN_TRUNCATED, s));
                        }
                    }
                }
            }
        }
        None => {
            for s in readable {
                if let Some(entry) = by_schema.get_mut(s) {
                    entry.warnings.push(warn_schema(WARN_PERMISSION_DENIED, s));
                }
            }
        }
    }
    Ok(RawBatchColumns { by_schema, unread_schemas, truncated })
}

struct SnapshotBudget {
    columns: usize,
    bytes: usize,
}

impl SnapshotBudget {
    fn add_schema(&mut self, out: &mut Completion, schema: &str, refs: &[ColumnRef]) -> bool {
        let Some(sch_id) = catalog_ident(schema.as_bytes()) else {
            out.warnings.push(warn_schema(WARN_SKIPPED_NAME, schema));
            return true;
        };
        let hdr_bytes = sch_id.name.len() + sch_id.display.len() + ROW_OVERHEAD;
        if self.bytes.saturating_add(hdr_bytes) > MAX_COMPLETION_BYTES {
            return false;
        }
        let sch_display = sch_id.display.clone();
        self.bytes = self.bytes.saturating_add(hdr_bytes);
        let mut cs = CompletionSchema { name: sch_id, tables: Vec::new() };
        let mut complete = true;
        let mut i = 0;
        while i < refs.len() && complete {
            let mut j = i;
            while j < refs.len() && refs[j].table == refs[i].table {
                j += 1;
            }
            match self.build_table(&sch_display, &refs[i..j], &mut out.warnings) {
                Ok(Some(t)) => cs.tables.push(t),
                Ok(None) => {}
                Err(()) => complete = false,
            }
            i = j;
        }
        out.schemas.push(cs);
        complete
    }

    fn build_table(&mut self, sch_display: &str, refs: &[ColumnRef], warnings: &mut Vec<Warning>) -> Result<Option<CompletionTable>, ()> {
        let Some(tname) = catalog_ident(&refs[0].table) else {
            warnings.push(Warning { code: WARN_SKIPPED_NAME.to_owned(), schema: sch_display.to_owned(), object: String::new() });
            return Ok(None);
        };
        let mut cols = 0usize;
        let mut bytes = tname.name.len() + tname.display.len() + ROW_OVERHEAD;
        let mut out_cols = Vec::with_capacity(refs.len());
        for r in refs {
            let Some(col_raw) = &r.column else { continue };
            let Some(cname) = catalog_ident(col_raw) else {
                warnings.push(Warning { code: WARN_SKIPPED_NAME.to_owned(), schema: sch_display.to_owned(), object: tname.display });
                return Ok(None);
            };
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
                    warnings.push(warn_schema(WARN_NOT_VISIBLE, s));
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
        let mut unread_schemas = HashSet::new();
        if !missing.is_empty() {
            let CatalogVal::Columns(batch) = super::run_pg_tx(&cc.handle, &cc.lease, CatalogOp::ColumnsBatch(&missing)).await? else {
                return Err(super::catalog_error(Code::Internal, "unexpected catalog response"));
            };
            batch_truncated = batch.truncated;
            unread_schemas = batch.unread_schemas;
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
            if unread_schemas.contains(s) {
                out.truncated = true;
                out.warnings.push(warn_schema(WARN_TRUNCATED, s));
                continue;
            }
            let Some(set) = cached.get(s) else { continue };
            out.warnings.extend(set.warnings.iter().cloned());
            if !budget.add_schema(&mut out, s, &set.refs) {
                out.truncated = true;
                out.warnings.push(warn_schema(WARN_TRUNCATED, s));
                break;
            }
        }
        if batch_truncated && !out.truncated {
            out.truncated = true;
            if !out.warnings.iter().any(|w| w.code == WARN_TRUNCATED) {
                out.warnings.push(Warning { code: WARN_TRUNCATED.to_owned(), schema: String::new(), object: String::new() });
            }
        }
        Ok(out)
    }
}
