//! PostgreSQL `pg_catalog` introspection queries running in a hardened `READ ONLY` transaction.

use std::collections::HashSet;

use super::model::{
    FkDirection, ObjectKind, Warning, GENERATED_IDENTITY_ALWAYS, GENERATED_IDENTITY_DEFAULT, GENERATED_STORED, GENERATED_VIRTUAL,
    MAX_CATALOG_COMMENT_BYTES, MAX_KEY_COLUMNS, MAX_OBJECTS, MAX_SCHEMAS, MAX_TABLE_COLUMNS, MAX_TABLE_INDEXES, WARN_NOT_VISIBLE,
    WARN_PERMISSION_DENIED,
};
use super::pg_sql::{
    PG_COLUMNS_SQL, PG_CURRENT_DB_SQL, PG_FK_INCOMING_SQL, PG_FK_OUTGOING_SQL, PG_INDEXES_SQL, PG_KEYS_SQL, PG_RELATIONS_SQL,
    PG_ROUTINES_SQL, PG_SCHEMAS_SQL, PG_SCHEMA_USABLE_SQL, PG_TABLE_SQL,
};
use super::raw::{RawColumn, RawForeignKey, RawIndex, RawKey, RawObject, RawObjectList, RawSchema, RawSchemaList, RawTableDescription};
use crate::pg::params::{parse_pg_text_array, PgCatalogErr, PgTx, RawRow};

pub(crate) enum PgReadErr {
    NotFound,
    Catalog(PgCatalogErr),
}

impl From<PgCatalogErr> for PgReadErr {
    fn from(err: PgCatalogErr) -> Self {
        Self::Catalog(err)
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

fn col_array(row: &RawRow, idx: usize) -> Result<Vec<Vec<u8>>, PgCatalogErr> {
    let Some(bytes) = row.get(idx).and_then(Option::as_deref) else {
        return Ok(Vec::new());
    };
    parse_pg_text_array(bytes)
}

fn rel_kind(relkind: &str) -> ObjectKind {
    match relkind {
        "v" => ObjectKind::View,
        "m" => ObjectKind::MaterializedView,
        "S" => ObjectKind::Sequence,
        _ => ObjectKind::Table,
    }
}

fn fk_action(code: &str) -> &'static [u8] {
    match code {
        "r" => b"RESTRICT",
        "c" => b"CASCADE",
        "n" => b"SET NULL",
        "d" => b"SET DEFAULT",
        _ => b"NO ACTION",
    }
}

fn parse_tuples(raw: &str) -> i64 {
    let Ok(val) = raw.parse::<f64>() else { return -1 };
    if val.is_finite() && val >= 0.0 && val < (i64::MAX as f64) {
        val as i64
    } else {
        -1
    }
}

pub(crate) async fn read_current_database(tx: &mut PgTx<'_>) -> Result<Vec<u8>, PgCatalogErr> {
    let rows = tx.query_params(PG_CURRENT_DB_SQL, &[], 1).await?;
    Ok(rows.first().map(|r| col_bytes(r, 0)).unwrap_or_default())
}

pub(crate) async fn read_schemas(tx: &mut PgTx<'_>) -> Result<RawSchemaList, PgCatalogErr> {
    let limit = (MAX_SCHEMAS + 1).to_string();
    let comment_cap = (MAX_CATALOG_COMMENT_BYTES + 1).to_string();
    let mut warnings = Vec::new();
    let schemas = match tx.query_optional(PG_SCHEMAS_SQL, &[&limit, &comment_cap], MAX_SCHEMAS + 1).await? {
        Some(rows) => {
            rows.into_iter().map(|r| RawSchema { name: col_bytes(&r, 0), comment: col_bytes(&r, 1), accessible: col_bool(&r, 2) }).collect()
        }
        None => {
            warnings.push(Warning { code: WARN_PERMISSION_DENIED.to_owned(), ..Warning::default() });
            Vec::new()
        }
    };
    let database = read_current_database(tx).await?;
    Ok(RawSchemaList { schemas, warnings, database })
}

pub(crate) async fn read_objects(tx: &mut PgTx<'_>, schema: &str) -> Result<RawObjectList, PgCatalogErr> {
    let mut warnings = Vec::new();
    let usable_rows = tx.query_params(PG_SCHEMA_USABLE_SQL, &[schema], 1).await?;
    match usable_rows.first() {
        None => {
            warnings.push(Warning { code: WARN_NOT_VISIBLE.to_owned(), schema: schema.to_owned(), object: String::new() });
            return Ok(RawObjectList { objects: Vec::new(), warnings });
        }
        Some(r) if !col_bool(r, 0) => {
            warnings.push(Warning { code: WARN_PERMISSION_DENIED.to_owned(), schema: schema.to_owned(), object: String::new() });
            return Ok(RawObjectList { objects: Vec::new(), warnings });
        }
        Some(_) => {}
    }
    let limit = (MAX_OBJECTS + 1).to_string();
    let mut objects = Vec::new();
    let mut denied = false;
    match tx.query_optional(PG_RELATIONS_SQL, &[schema, &limit], MAX_OBJECTS + 1).await? {
        Some(rows) => {
            for r in rows {
                objects.push(RawObject { name: col_bytes(&r, 0), kind: rel_kind(col_str(&r, 1)) });
            }
        }
        None => denied = true,
    }
    match tx.query_optional(PG_ROUTINES_SQL, &[schema, &limit], MAX_OBJECTS + 1).await? {
        Some(rows) => {
            for r in rows {
                let kind = if col_str(&r, 1) == "p" { ObjectKind::Procedure } else { ObjectKind::Function };
                objects.push(RawObject { name: col_bytes(&r, 0), kind });
            }
        }
        None => denied = true,
    }
    if denied {
        warnings.push(Warning { code: WARN_PERMISSION_DENIED.to_owned(), schema: schema.to_owned(), object: String::new() });
    }
    Ok(RawObjectList { objects, warnings })
}

struct TableTarget {
    oid: String,
    kind: ObjectKind,
    estimated_rows: i64,
    comment: Vec<u8>,
    usable: bool,
}

async fn lookup_table(tx: &mut PgTx<'_>, schema: &str, table: &str, text_cap: &str) -> Result<TableTarget, PgReadErr> {
    let rows = tx.query_params(PG_TABLE_SQL, &[schema, table, text_cap], 1).await?;
    let Some(r) = rows.first() else { return Err(PgReadErr::NotFound) };
    Ok(TableTarget {
        oid: col_str(r, 0).to_owned(),
        kind: rel_kind(col_str(r, 1)),
        estimated_rows: parse_tuples(col_str(r, 2)),
        comment: col_bytes(r, 3),
        usable: col_bool(r, 4),
    })
}

async fn read_columns(tx: &mut PgTx<'_>, oid: &str, text_cap: &str) -> Result<Option<Vec<RawColumn>>, PgCatalogErr> {
    let limit = (MAX_TABLE_COLUMNS + 1).to_string();
    let Some(rows) = tx.query_optional(PG_COLUMNS_SQL, &[oid, &limit, text_cap, text_cap], MAX_TABLE_COLUMNS + 1).await? else {
        return Ok(None);
    };
    let cols = rows
        .into_iter()
        .map(|r| {
            let ordinal = col_str(&r, 6).parse::<u32>().unwrap_or(0);
            let identity = col_str(&r, 7);
            let gen_flag = col_str(&r, 8);
            let (generated, has_default) = if gen_flag == "s" {
                (GENERATED_STORED.to_owned(), false)
            } else if gen_flag == "v" {
                (GENERATED_VIRTUAL.to_owned(), false)
            } else if identity == "a" {
                (GENERATED_IDENTITY_ALWAYS.to_owned(), col_bool(&r, 4))
            } else if identity == "d" {
                (GENERATED_IDENTITY_DEFAULT.to_owned(), col_bool(&r, 4))
            } else {
                (String::new(), col_bool(&r, 4))
            };
            RawColumn {
                name: col_bytes(&r, 0),
                ordinal,
                col_type: col_bytes(&r, 1),
                nullable: col_bool(&r, 2),
                default_expression: col_bytes(&r, 3),
                has_default,
                generated,
                comment: col_bytes(&r, 5),
            }
        })
        .collect();
    Ok(Some(cols))
}

async fn read_keys(
    tx: &mut PgTx<'_>,
    oid: &str,
    key_cap: &str,
    idx_cap: &str,
) -> Result<Option<(Option<RawKey>, Vec<RawKey>)>, PgCatalogErr> {
    let Some(rows) = tx.query_optional(PG_KEYS_SQL, &[oid, key_cap, idx_cap], MAX_TABLE_INDEXES + 1).await? else {
        return Ok(None);
    };
    let mut primary = None;
    let mut uniques = Vec::new();
    for r in rows {
        let key = RawKey { name: col_bytes(&r, 0), columns: col_array(&r, 2)? };
        if col_str(&r, 1) == "p" {
            primary = Some(key);
        } else {
            uniques.push(key);
        }
    }
    Ok(Some((primary, uniques)))
}

async fn read_indexes(
    tx: &mut PgTx<'_>,
    oid: &str,
    key_cap: &str,
    idx_cap: &str,
    text_cap: &str,
) -> Result<Option<Vec<RawIndex>>, PgCatalogErr> {
    let Some(rows) = tx.query_optional(PG_INDEXES_SQL, &[oid, key_cap, idx_cap, text_cap], MAX_TABLE_INDEXES + 1).await? else {
        return Ok(None);
    };
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(RawIndex {
            name: col_bytes(&r, 0),
            unique: col_bool(&r, 1),
            primary: col_bool(&r, 2),
            method: col_bytes(&r, 3),
            definition: col_bytes(&r, 4),
            columns: col_array(&r, 5)?,
            constraint: col_bool(&r, 6),
        });
    }
    Ok(Some(out))
}

async fn read_fks(
    tx: &mut PgTx<'_>,
    sql: &str,
    oid: &str,
    dir: FkDirection,
    key_cap: &str,
    idx_cap: &str,
    warnings: &mut Vec<Warning>,
) -> Result<Option<(Vec<RawForeignKey>, bool)>, PgCatalogErr> {
    let Some(rows) = tx.query_optional(sql, &[oid, key_cap, idx_cap], MAX_TABLE_INDEXES + 1).await? else {
        return Ok(None);
    };
    let truncated = rows.len() > MAX_TABLE_INDEXES;
    let mut denied_schemas: HashSet<Vec<u8>> = HashSet::new();
    let mut out = Vec::with_capacity(rows.len().min(MAX_TABLE_INDEXES));
    for r in rows.into_iter().take(MAX_TABLE_INDEXES) {
        let schema_bytes = col_bytes(&r, 1);
        let usable = col_bool(&r, 9);
        if dir == FkDirection::Incoming && !usable {
            if denied_schemas.insert(schema_bytes.clone()) {
                warnings.push(Warning {
                    code: WARN_PERMISSION_DENIED.to_owned(),
                    schema: String::from_utf8_lossy(&schema_bytes).into_owned(),
                    object: String::new(),
                });
            }
            continue;
        }
        out.push(RawForeignKey {
            name: col_bytes(&r, 0),
            direction: dir,
            schema: schema_bytes,
            table: col_bytes(&r, 2),
            columns: col_array(&r, 3)?,
            ref_schema: col_bytes(&r, 4),
            ref_table: col_bytes(&r, 5),
            ref_columns: col_array(&r, 6)?,
            on_update: fk_action(col_str(&r, 7)).to_vec(),
            on_delete: fk_action(col_str(&r, 8)).to_vec(),
        });
    }
    Ok(Some((out, truncated)))
}

/// Reads a full table, view, or materialized view description inside the caller's single transaction.
pub(crate) async fn read_table(tx: &mut PgTx<'_>, schema: &str, table: &str) -> Result<RawTableDescription, PgReadErr> {
    let text_cap = (MAX_CATALOG_COMMENT_BYTES + 1).to_string();
    let key_cap = (MAX_KEY_COLUMNS + 1).to_string();
    let idx_cap = (MAX_TABLE_INDEXES + 1).to_string();
    let target = lookup_table(tx, schema, table, &text_cap).await?;
    let mut raw = RawTableDescription {
        schema: schema.as_bytes().to_vec(),
        name: table.as_bytes().to_vec(),
        kind: target.kind,
        comment: target.comment,
        columns: Vec::new(),
        primary_key: None,
        unique_keys: Vec::new(),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        foreign_keys_truncated: false,
        referenced_by: Vec::new(),
        referenced_by_truncated: false,
        estimated_rows: target.estimated_rows,
        warnings: Vec::new(),
    };
    if !target.usable {
        raw.warnings.push(Warning { code: WARN_PERMISSION_DENIED.to_owned(), schema: schema.to_owned(), object: table.to_owned() });
        return Ok(raw);
    }
    let mut denied = false;
    match read_columns(tx, &target.oid, &text_cap).await? {
        Some(cols) => raw.columns = cols,
        None => denied = true,
    }
    match read_keys(tx, &target.oid, &key_cap, &idx_cap).await? {
        Some((pk, uqs)) => {
            raw.primary_key = pk;
            raw.unique_keys = uqs;
        }
        None => denied = true,
    }
    match read_indexes(tx, &target.oid, &key_cap, &idx_cap, &text_cap).await? {
        Some(ixs) => raw.indexes = ixs,
        None => denied = true,
    }
    match read_fks(tx, PG_FK_OUTGOING_SQL, &target.oid, FkDirection::Outgoing, &key_cap, &idx_cap, &mut raw.warnings).await? {
        Some((fks, truncated)) => {
            raw.foreign_keys = fks;
            raw.foreign_keys_truncated = truncated;
        }
        None => denied = true,
    }
    match read_fks(tx, PG_FK_INCOMING_SQL, &target.oid, FkDirection::Incoming, &key_cap, &idx_cap, &mut raw.warnings).await? {
        Some((fks, truncated)) => {
            raw.referenced_by = fks;
            raw.referenced_by_truncated = truncated;
        }
        None => denied = true,
    }
    if denied {
        raw.warnings.push(Warning { code: WARN_PERMISSION_DENIED.to_owned(), schema: schema.to_owned(), object: table.to_owned() });
    }
    Ok(raw)
}
