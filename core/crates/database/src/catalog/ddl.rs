//! PostgreSQL `TableDdl` reconstruction using hardened `pg_catalog` reads.
//!
//! Never returns partial or wrong SQL: any permission denial, truncation, skipped or invalid
//! identifier, unsupported object kind, or total length above [`MAX_DDL_BYTES`] yields an empty
//! `text` alongside its warnings. Every identifier written by Fugue is quoted from exact server
//! bytes; constraint, index, default, and view definitions use the DDL budget rather than the
//! 4 KiB comment cap.

use std::fmt;
use std::sync::Arc;

use fugue_platform::errcode::Error;

use super::model::{
    ObjectKind, Warning, MAX_CATALOG_NAME_BYTES, MAX_TABLE_COLUMNS, MAX_TABLE_INDEXES, WARN_PERMISSION_DENIED, WARN_SKIPPED_NAME,
    WARN_TRUNCATED,
};
use super::postgres::PgReadErr;
use super::text::{catalog_ident, check_names, display_name, hidden};
use super::{CatalogOp, CatalogVal};
use crate::pg::params::{PgCatalogErr, PgTx, RawRow};
use crate::service::Database;

/// Maximum reconstructed DDL length returned by `TableDdl` (256 KiB).
pub const MAX_DDL_BYTES: usize = 256 * 1024;
/// Warning code: object kind has clauses Fugue does not reconstruct (partitioned or foreign table).
pub const WARN_DDL_UNSUPPORTED: &str = "ddl_unsupported";

pub(crate) const PG_DDL_TABLE_SQL: &str = "\
SELECT c.oid::bigint, c.relkind::text, pg_catalog.has_schema_privilege(n.oid, 'USAGE') \
FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p', 'v', 'm', 'f')";

pub(crate) const PG_DDL_COLUMNS_SQL: &str = "\
SELECT a.attname::text, pg_catalog.left(pg_catalog.format_type(a.atttypid, a.atttypmod), $3::int), \
NOT a.attnotnull, pg_catalog.left(COALESCE(pg_catalog.pg_get_expr(d.adbin, d.adrelid), ''), $3::int), \
d.adbin IS NOT NULL, a.attidentity::text, a.attgenerated::text \
FROM pg_catalog.pg_attribute a LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
WHERE a.attrelid = $1::bigint::oid AND a.attnum > 0 AND NOT a.attisdropped \
ORDER BY a.attnum LIMIT $2::bigint";

// Uses pg_get_constraintdef so DEFERRABLE, MATCH, NOT VALID, CHECK, EXCLUDE, PK, UNIQUE, and FK
// clauses all survive verbatim.
pub(crate) const PG_DDL_CONSTRAINTS_SQL: &str = "\
SELECT con.conname::text, pg_catalog.left(pg_catalog.pg_get_constraintdef(con.oid), $3::int) \
FROM pg_catalog.pg_constraint con \
WHERE con.conrelid = $1::bigint::oid AND con.contype IN ('p', 'u', 'c', 'x', 'f') \
AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint p WHERE p.oid = con.conparentid AND p.conrelid = con.conrelid) \
ORDER BY CASE con.contype WHEN 'p' THEN 1 WHEN 'u' THEN 2 WHEN 'c' THEN 3 WHEN 'x' THEN 4 ELSE 5 END, con.conname, con.oid \
LIMIT $2::bigint";

pub(crate) const PG_DDL_INDEXES_SQL: &str = "\
SELECT pg_catalog.left(pg_catalog.pg_get_indexdef(i.indexrelid), $3::int) \
FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
WHERE i.indrelid = $1::bigint::oid \
AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint c WHERE c.conindid = i.indexrelid AND c.contype IN ('p', 'u', 'x')) \
ORDER BY ic.relname LIMIT $2::bigint";

pub(crate) const PG_DDL_VIEW_DEF_SQL: &str = "SELECT pg_catalog.left(pg_catalog.pg_get_viewdef($1::bigint::oid, true), $2::int)";

/// Result of `TableDdl`. `Debug` omits `text` because identifiers may hold untrusted server data.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Ddl {
    pub text: String,
    pub has_hidden_characters: bool,
    pub warnings: Vec<Warning>,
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

pub(crate) struct RawDdlColumn {
    pub(crate) name: Vec<u8>,
    pub(crate) col_type: Vec<u8>,
    pub(crate) nullable: bool,
    pub(crate) default_expr: Vec<u8>,
    pub(crate) has_default: bool,
    pub(crate) identity: Vec<u8>,
    pub(crate) generated: Vec<u8>,
}

pub(crate) struct RawDdl {
    pub(crate) schema: Vec<u8>,
    pub(crate) table: Vec<u8>,
    pub(crate) kind: ObjectKind,
    pub(crate) view_def: Vec<u8>,
    pub(crate) columns: Vec<RawDdlColumn>,
    pub(crate) constraints: Vec<(Vec<u8>, Vec<u8>)>,
    pub(crate) indexes: Vec<Vec<u8>>,
    pub(crate) warnings: Vec<Warning>,
}

/// Quotes a PostgreSQL identifier using double quotes with embedded quotes doubled.
pub(crate) fn quote_pg(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Reports whether `s` holds any hidden character other than `\n` or `\t`.
pub(crate) fn has_hidden_non_ws(s: &str) -> bool {
    s.chars().any(|c| c != '\n' && c != '\t' && hidden(c))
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

fn warn(code: &str, schema: &str, table: &str) -> Warning {
    Warning { code: code.to_owned(), schema: display_name(schema), object: display_name(table) }
}

fn exact_ident<'a>(raw: &'a [u8], schema: &str, table: &str, warnings: &mut Vec<Warning>) -> Option<&'a str> {
    if catalog_ident(raw).is_none() || raw.len() > MAX_CATALOG_NAME_BYTES {
        warnings.push(warn(WARN_SKIPPED_NAME, schema, table));
        return None;
    }
    std::str::from_utf8(raw).ok()
}

fn exact_sql_part<'a>(raw: &'a [u8], schema: &str, table: &str, warnings: &mut Vec<Warning>) -> Option<&'a str> {
    if raw.len() > MAX_DDL_BYTES {
        warnings.push(warn(WARN_TRUNCATED, schema, table));
        return None;
    }
    if raw.contains(&0) {
        warnings.push(warn(WARN_SKIPPED_NAME, schema, table));
        return None;
    }
    match std::str::from_utf8(raw) {
        Ok(s) => Some(s),
        Err(_) => {
            warnings.push(warn(WARN_SKIPPED_NAME, schema, table));
            None
        }
    }
}

/// Reads all DDL parts of a table, view, or materialized view inside one `READ ONLY` transaction.
pub(crate) async fn read_ddl(tx: &mut PgTx<'_>, schema: &str, table: &str) -> Result<RawDdl, PgReadErr> {
    let rows = tx.query_params(PG_DDL_TABLE_SQL, &[schema, table], 1).await?;
    let Some(r) = rows.first() else { return Err(PgReadErr::NotFound) };
    let oid = col_str(r, 0).to_owned();
    let relkind = col_str(r, 1).to_owned();
    let usable = col_bool(r, 2);
    let mut raw = RawDdl {
        schema: schema.as_bytes().to_vec(),
        table: table.as_bytes().to_vec(),
        kind: rel_kind(&relkind),
        view_def: Vec::new(),
        columns: Vec::new(),
        constraints: Vec::new(),
        indexes: Vec::new(),
        warnings: Vec::new(),
    };
    if !usable {
        raw.warnings.push(warn(WARN_PERMISSION_DENIED, schema, table));
        return Ok(raw);
    }
    if relkind == "p" || relkind == "f" {
        raw.warnings.push(warn(WARN_DDL_UNSUPPORTED, schema, table));
        return Ok(raw);
    }
    let text_cap = (MAX_DDL_BYTES + 1).to_string();
    let col_cap = (MAX_TABLE_COLUMNS + 1).to_string();
    let idx_cap = (MAX_TABLE_INDEXES + 1).to_string();
    let q = DdlQuery { oid: &oid, text_cap: &text_cap, col_cap: &col_cap, idx_cap: &idx_cap, schema, table };
    read_ddl_sections(tx, &q, &mut raw).await?;
    Ok(raw)
}

struct DdlQuery<'a> {
    oid: &'a str,
    text_cap: &'a str,
    col_cap: &'a str,
    idx_cap: &'a str,
    schema: &'a str,
    table: &'a str,
}

async fn read_ddl_sections(tx: &mut PgTx<'_>, q: &DdlQuery<'_>, raw: &mut RawDdl) -> Result<(), PgCatalogErr> {
    let (oid, text_cap, col_cap, idx_cap, schema, table) = (q.oid, q.text_cap, q.col_cap, q.idx_cap, q.schema, q.table);
    if matches!(raw.kind, ObjectKind::View | ObjectKind::MaterializedView) {
        match tx.query_optional(PG_DDL_VIEW_DEF_SQL, &[oid, text_cap], 1).await? {
            Some(rows) => {
                raw.view_def = rows.first().map(|r| col_bytes(r, 0)).unwrap_or_default();
            }
            None => raw.warnings.push(warn(WARN_PERMISSION_DENIED, schema, table)),
        }
    } else {
        match tx.query_optional(PG_DDL_COLUMNS_SQL, &[oid, col_cap, text_cap], MAX_TABLE_COLUMNS + 1).await? {
            Some(rows) => {
                if rows.len() > MAX_TABLE_COLUMNS {
                    raw.warnings.push(warn(WARN_TRUNCATED, schema, table));
                }
                for r in rows.into_iter().take(MAX_TABLE_COLUMNS) {
                    raw.columns.push(RawDdlColumn {
                        name: col_bytes(&r, 0),
                        col_type: col_bytes(&r, 1),
                        nullable: col_bool(&r, 2),
                        default_expr: col_bytes(&r, 3),
                        has_default: col_bool(&r, 4),
                        identity: col_bytes(&r, 5),
                        generated: col_bytes(&r, 6),
                    });
                }
            }
            None => raw.warnings.push(warn(WARN_PERMISSION_DENIED, schema, table)),
        }
        match tx.query_optional(PG_DDL_CONSTRAINTS_SQL, &[oid, idx_cap, text_cap], MAX_TABLE_INDEXES + 1).await? {
            Some(rows) => {
                if rows.len() > MAX_TABLE_INDEXES {
                    raw.warnings.push(warn(WARN_TRUNCATED, schema, table));
                }
                for r in rows.into_iter().take(MAX_TABLE_INDEXES) {
                    raw.constraints.push((col_bytes(&r, 0), col_bytes(&r, 1)));
                }
            }
            None => raw.warnings.push(warn(WARN_PERMISSION_DENIED, schema, table)),
        }
    }
    match tx.query_optional(PG_DDL_INDEXES_SQL, &[oid, idx_cap, text_cap], MAX_TABLE_INDEXES + 1).await? {
        Some(rows) => {
            if rows.len() > MAX_TABLE_INDEXES {
                raw.warnings.push(warn(WARN_TRUNCATED, schema, table));
            }
            for r in rows.into_iter().take(MAX_TABLE_INDEXES) {
                raw.indexes.push(col_bytes(&r, 0));
            }
        }
        None => raw.warnings.push(warn(WARN_PERMISSION_DENIED, schema, table)),
    }
    Ok(())
}

/// Assembles the final `Ddl` from raw parts, withholding text on any warning or cap overflow.
pub(crate) fn build_ddl(raw: RawDdl) -> Ddl {
    let schema_disp = String::from_utf8_lossy(&raw.schema).into_owned();
    let table_disp = String::from_utf8_lossy(&raw.table).into_owned();
    let mut warnings = raw.warnings;
    if !warnings.is_empty() {
        return Ddl { text: String::new(), has_hidden_characters: false, warnings };
    }
    let Some(schema) = exact_ident(&raw.schema, &schema_disp, &table_disp, &mut warnings) else {
        return Ddl { text: String::new(), has_hidden_characters: false, warnings };
    };
    let Some(table) = exact_ident(&raw.table, &schema_disp, &table_disp, &mut warnings) else {
        return Ddl { text: String::new(), has_hidden_characters: false, warnings };
    };
    let qualified = format!("{}.{}", quote_pg(schema), quote_pg(table));
    let mut text = if matches!(raw.kind, ObjectKind::View | ObjectKind::MaterializedView) {
        let Some(body) = exact_sql_part(&raw.view_def, schema, table, &mut warnings) else {
            return Ddl { text: String::new(), has_hidden_characters: false, warnings };
        };
        let verb = if raw.kind == ObjectKind::MaterializedView { "CREATE MATERIALIZED VIEW" } else { "CREATE VIEW" };
        format!("{verb} {qualified} AS\n{}\n", body.trim())
    } else {
        let mut lines = Vec::with_capacity(raw.columns.len() + raw.constraints.len());
        for col in &raw.columns {
            if let Some(line) = build_column_line(col, schema, table, &mut warnings) {
                lines.push(format!("    {line}"));
            }
        }
        for (name_raw, def_raw) in &raw.constraints {
            if let (Some(cname), Some(cdef)) =
                (exact_ident(name_raw, schema, table, &mut warnings), exact_sql_part(def_raw, schema, table, &mut warnings))
            {
                lines.push(format!("    CONSTRAINT {} {cdef}", quote_pg(cname)));
            }
        }
        format!("CREATE TABLE {qualified} (\n{}\n);\n", lines.join(",\n"))
    };
    for ix_raw in &raw.indexes {
        if let Some(ix_def) = exact_sql_part(ix_raw, schema, table, &mut warnings) {
            text.push('\n');
            text.push_str(ix_def);
            text.push_str(";\n");
        }
    }
    if text.len() > MAX_DDL_BYTES {
        warnings.push(warn(WARN_TRUNCATED, schema, table));
    }
    if !warnings.is_empty() {
        return Ddl { text: String::new(), has_hidden_characters: false, warnings };
    }
    let has_hidden_characters = has_hidden_non_ws(&text);
    Ddl { text, has_hidden_characters, warnings }
}

fn build_column_line(col: &RawDdlColumn, schema: &str, table: &str, warnings: &mut Vec<Warning>) -> Option<String> {
    let cname = exact_ident(&col.name, schema, table, warnings)?;
    let ctype = exact_sql_part(&col.col_type, schema, table, warnings)?;
    let default_expr = exact_sql_part(&col.default_expr, schema, table, warnings)?;
    let mut line = format!("{} {ctype}", quote_pg(cname));
    let gen_flag = col.generated.as_slice();
    let id_flag = col.identity.as_slice();
    if gen_flag == b"s" {
        line.push_str(&format!(" GENERATED ALWAYS AS ({default_expr}) STORED"));
    } else if gen_flag == b"v" {
        line.push_str(&format!(" GENERATED ALWAYS AS ({default_expr}) VIRTUAL"));
    } else if id_flag == b"a" {
        line.push_str(" GENERATED ALWAYS AS IDENTITY");
    } else if id_flag == b"d" {
        line.push_str(" GENERATED BY DEFAULT AS IDENTITY");
    }
    if !col.nullable {
        line.push_str(" NOT NULL");
    }
    if col.has_default && gen_flag.is_empty() && id_flag.is_empty() {
        line.push_str(&format!(" DEFAULT {default_expr}"));
    }
    Some(line)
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
