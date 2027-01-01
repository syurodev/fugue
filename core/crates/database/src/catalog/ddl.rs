//! PostgreSQL `TableDdl` read path and data types using hardened `pg_catalog` reads.
//!
//! Never returns partial or wrong SQL: any permission denial, truncation, skipped or invalid
//! identifier, unsupported object kind, or total length above [`MAX_DDL_BYTES`] yields an empty
//! `text` alongside its warnings. One running byte budget covers all definition reads.

use std::fmt;
use std::sync::Arc;

use fugue_platform::errcode::Error;

use super::ddl_build::build_ddl;
pub(crate) use super::ddl_build::{ddl_warn, DdlBudget, RawDdl, RawDdlColumn, RawDdlOwnedSeq, RawDdlSeqOptions};
use super::ddl_sql::{
    PG_DDL_COLUMNS_SQL, PG_DDL_CONSTRAINTS_SQL, PG_DDL_INDEXES_SQL, PG_DDL_OWNED_SEQS_SQL, PG_DDL_TABLE_SQL, PG_DDL_VIEW_DEF_SQL,
};
use super::model::{ObjectKind, MAX_TABLE_COLUMNS, MAX_TABLE_INDEXES, WARN_PERMISSION_DENIED, WARN_SKIPPED_NAME, WARN_TRUNCATED};
use super::postgres::PgReadErr;
use super::text::check_names;
use super::{CatalogOp, CatalogVal};
use crate::pg::params::{parse_pg_text_array, PgCatalogErr, PgTx, RawRow};
use crate::service::Database;

/// Maximum reconstructed DDL length returned by `TableDdl` (256 KiB).
pub const MAX_DDL_BYTES: usize = 256 * 1024;
/// Warning code: object has clauses or kind Fugue does not reconstruct (partitioned, partition,
/// inherited, or foreign table).
pub const WARN_DDL_UNSUPPORTED: &str = "ddl_unsupported";

/// Result of `TableDdl`. `Debug` omits `text` because identifiers may hold untrusted server data.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Ddl {
    pub text: String,
    pub has_hidden_characters: bool,
    pub warnings: Vec<super::model::Warning>,
}

impl fmt::Debug for Ddl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ddl")
            .field("text_len", &self.text.len())
            .field("has_hidden_characters", &self.has_hidden_characters)
            .field("warnings_len", &self.warnings.len())
            .finish()
    }
}

fn col_bytes(row: &RawRow, idx: usize) -> Vec<u8> {
    row.get(idx).and_then(Clone::clone).unwrap_or_default()
}

fn col_str(row: &RawRow, idx: usize) -> &str {
    row.get(idx).and_then(Option::as_deref).and_then(|b| std::str::from_utf8(b).ok()).unwrap_or("")
}

fn col_bool(row: &RawRow, idx: usize) -> bool {
    col_str(row, idx) == "t"
}

fn rel_kind(code: &str) -> ObjectKind {
    match code {
        "v" => ObjectKind::View,
        "m" => ObjectKind::MaterializedView,
        "S" => ObjectKind::Sequence,
        _ => ObjectKind::Table,
    }
}

fn parse_column_row(r: &RawRow) -> RawDdlColumn {
    let identity = col_bytes(r, 5);
    let seq_start = col_bytes(r, 9);
    let identity_seq = if !identity.is_empty() && !seq_start.is_empty() {
        Some(RawDdlSeqOptions {
            start: seq_start,
            increment: col_bytes(r, 10),
            min: col_bytes(r, 11),
            max: col_bytes(r, 12),
            cache: col_bytes(r, 13),
            cycle: col_bool(r, 14),
        })
    } else {
        None
    };
    RawDdlColumn {
        name: col_bytes(r, 0),
        col_type: col_bytes(r, 1),
        nullable: col_bool(r, 2),
        default_expr: col_bytes(r, 3),
        has_default: col_bool(r, 4),
        identity,
        generated: col_bytes(r, 6),
        coll_schema: col_bytes(r, 7),
        coll_name: col_bytes(r, 8),
        identity_seq,
    }
}

fn parse_owned_seq_row(r: &RawRow) -> (RawDdlOwnedSeq, bool) {
    let usable = col_bool(r, 10);
    let seq = RawDdlOwnedSeq {
        schema: col_bytes(r, 0),
        name: col_bytes(r, 1),
        data_type: col_bytes(r, 2),
        opts: RawDdlSeqOptions {
            start: col_bytes(r, 3),
            increment: col_bytes(r, 4),
            min: col_bytes(r, 5),
            max: col_bytes(r, 6),
            cache: col_bytes(r, 7),
            cycle: col_bool(r, 8),
        },
        owner_col: col_bytes(r, 9),
    };
    (seq, usable)
}

/// Reads all DDL parts of a table, view, or materialized view inside one `READ ONLY` transaction.
pub(crate) async fn read_ddl(tx: &mut PgTx<'_>, schema: &str, table: &str) -> Result<RawDdl, PgReadErr> {
    let rows = tx.query_params(PG_DDL_TABLE_SQL, &[schema, table], 1).await?;
    let Some(r) = rows.first() else { return Err(PgReadErr::NotFound) };
    let oid = col_str(r, 0).to_owned();
    let relkind = col_str(r, 1).to_owned();
    let usable = col_bool(r, 2);
    let relpersistence = col_bytes(r, 3);
    let row_security = col_bool(r, 4);
    let force_row_security = col_bool(r, 5);
    let is_partition = col_bool(r, 6);
    let has_inherits = col_bool(r, 7);
    let raw_opts = col_bytes(r, 8);
    let mut raw = RawDdl {
        schema: schema.as_bytes().to_vec(),
        table: table.as_bytes().to_vec(),
        kind: rel_kind(&relkind),
        relpersistence,
        row_security,
        force_row_security,
        reloptions: Vec::new(),
        view_def: Vec::new(),
        columns: Vec::new(),
        constraints: Vec::new(),
        owned_seqs: Vec::new(),
        indexes: Vec::new(),
        warnings: Vec::new(),
    };
    if !usable {
        raw.warnings.push(ddl_warn(WARN_PERMISSION_DENIED, schema, table));
        return Ok(raw);
    }
    if relkind == "p" || relkind == "f" || is_partition || has_inherits {
        raw.warnings.push(ddl_warn(WARN_DDL_UNSUPPORTED, schema, table));
        return Ok(raw);
    }
    let mut budget = DdlBudget::new(MAX_DDL_BYTES);
    match parse_pg_text_array(&raw_opts) {
        Ok(opts) => {
            for opt in opts {
                if !budget.take(opt.len()) {
                    raw.warnings.push(ddl_warn(WARN_TRUNCATED, schema, table));
                    return Ok(raw);
                }
                raw.reloptions.push(opt);
            }
        }
        Err(_) => {
            raw.warnings.push(ddl_warn(WARN_SKIPPED_NAME, schema, table));
            return Ok(raw);
        }
    }
    let col_cap = (MAX_TABLE_COLUMNS + 1).to_string();
    let idx_cap = (MAX_TABLE_INDEXES + 1).to_string();
    let q = DdlQuery { oid: &oid, col_cap: &col_cap, idx_cap: &idx_cap, schema, table };
    read_ddl_sections(tx, &q, &mut budget, &mut raw).await?;
    Ok(raw)
}

struct DdlQuery<'a> {
    oid: &'a str,
    col_cap: &'a str,
    idx_cap: &'a str,
    schema: &'a str,
    table: &'a str,
}

async fn read_ddl_sections(tx: &mut PgTx<'_>, q: &DdlQuery<'_>, budget: &mut DdlBudget, raw: &mut RawDdl) -> Result<(), PgCatalogErr> {
    if matches!(raw.kind, ObjectKind::View | ObjectKind::MaterializedView) {
        read_view_def(tx, q, budget, raw).await?;
    } else {
        read_table_parts(tx, q, budget, raw).await?;
    }
    if !budget.is_over() {
        read_indexes(tx, q, budget, raw).await?;
    }
    Ok(())
}

async fn read_view_def(tx: &mut PgTx<'_>, q: &DdlQuery<'_>, budget: &mut DdlBudget, raw: &mut RawDdl) -> Result<(), PgCatalogErr> {
    let cap = budget.text_cap();
    match tx.query_optional_bounded(PG_DDL_VIEW_DEF_SQL, &[q.oid, &cap], 1, budget.left()).await? {
        Some(res) => {
            if res.byte_truncated {
                budget.mark_over();
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
                return Ok(());
            }
            let body = res.rows.first().map(|r| col_bytes(r, 0)).unwrap_or_default();
            if budget.take(body.len()) {
                raw.view_def = body;
            } else {
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
            }
        }
        None => raw.warnings.push(ddl_warn(WARN_PERMISSION_DENIED, q.schema, q.table)),
    }
    Ok(())
}

async fn read_table_parts(tx: &mut PgTx<'_>, q: &DdlQuery<'_>, budget: &mut DdlBudget, raw: &mut RawDdl) -> Result<(), PgCatalogErr> {
    let cap = budget.text_cap();
    match tx.query_optional_bounded(PG_DDL_COLUMNS_SQL, &[q.oid, q.col_cap, &cap], MAX_TABLE_COLUMNS + 1, budget.left()).await? {
        Some(res) => {
            if res.byte_truncated {
                budget.mark_over();
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
                return Ok(());
            }
            if res.rows.len() > MAX_TABLE_COLUMNS {
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
            }
            for r in res.rows.into_iter().take(MAX_TABLE_COLUMNS) {
                let col = parse_column_row(&r);
                if !budget.take(col.byte_len()) {
                    raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
                    return Ok(());
                }
                raw.columns.push(col);
            }
        }
        None => raw.warnings.push(ddl_warn(WARN_PERMISSION_DENIED, q.schema, q.table)),
    }
    if budget.is_over() {
        return Ok(());
    }
    let cap = budget.text_cap();
    match tx.query_optional_bounded(PG_DDL_CONSTRAINTS_SQL, &[q.oid, q.idx_cap, &cap], MAX_TABLE_INDEXES + 1, budget.left()).await? {
        Some(res) => {
            if res.byte_truncated {
                budget.mark_over();
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
                return Ok(());
            }
            if res.rows.len() > MAX_TABLE_INDEXES {
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
            }
            for r in res.rows.into_iter().take(MAX_TABLE_INDEXES) {
                let name = col_bytes(&r, 0);
                let def = col_bytes(&r, 1);
                if !budget.take(name.len() + def.len()) {
                    raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
                    return Ok(());
                }
                raw.constraints.push((name, def));
            }
        }
        None => raw.warnings.push(ddl_warn(WARN_PERMISSION_DENIED, q.schema, q.table)),
    }
    if budget.is_over() {
        return Ok(());
    }
    match tx.query_optional_bounded(PG_DDL_OWNED_SEQS_SQL, &[q.oid, q.idx_cap], MAX_TABLE_INDEXES + 1, budget.left()).await? {
        Some(res) => {
            if res.byte_truncated {
                budget.mark_over();
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
                return Ok(());
            }
            if res.rows.len() > MAX_TABLE_INDEXES {
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
            }
            for r in res.rows.into_iter().take(MAX_TABLE_INDEXES) {
                let (seq, usable) = parse_owned_seq_row(&r);
                if !usable {
                    raw.warnings.push(ddl_warn(WARN_PERMISSION_DENIED, q.schema, q.table));
                    continue;
                }
                if !budget.take(seq.byte_len()) {
                    raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
                    return Ok(());
                }
                raw.owned_seqs.push(seq);
            }
        }
        None => raw.warnings.push(ddl_warn(WARN_PERMISSION_DENIED, q.schema, q.table)),
    }
    Ok(())
}

async fn read_indexes(tx: &mut PgTx<'_>, q: &DdlQuery<'_>, budget: &mut DdlBudget, raw: &mut RawDdl) -> Result<(), PgCatalogErr> {
    let cap = budget.text_cap();
    match tx.query_optional_bounded(PG_DDL_INDEXES_SQL, &[q.oid, q.idx_cap, &cap], MAX_TABLE_INDEXES + 1, budget.left()).await? {
        Some(res) => {
            if res.byte_truncated {
                budget.mark_over();
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
                return Ok(());
            }
            if res.rows.len() > MAX_TABLE_INDEXES {
                raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
            }
            for r in res.rows.into_iter().take(MAX_TABLE_INDEXES) {
                let ix = col_bytes(&r, 0);
                if !budget.take(ix.len()) {
                    raw.warnings.push(ddl_warn(WARN_TRUNCATED, q.schema, q.table));
                    return Ok(());
                }
                raw.indexes.push(ix);
            }
        }
        None => raw.warnings.push(ddl_warn(WARN_PERMISSION_DENIED, q.schema, q.table)),
    }
    Ok(())
}

impl Database {
    /// Reconstructs the DDL of a table, view, or materialized view (never cached).
    pub async fn table_ddl(
        self: &Arc<Self>,
        id: &str,
        workspace_id: &str,
        database: &str,
        schema: &str,
        table: &str,
    ) -> Result<Ddl, Error> {
        check_names(&[schema, table])?;
        let (cc, effective_db) = self.catalog_for(id, workspace_id, database).await?;
        cc.require_schema(&effective_db, schema)?;
        let CatalogVal::Ddl(raw) = super::run_pg_tx(&cc.handle, &cc.lease, CatalogOp::Ddl(schema, table)).await? else {
            return Err(super::catalog_error(fugue_platform::errcode::Code::Internal, "unexpected catalog response"));
        };
        Ok(build_ddl(*raw))
    }
}
