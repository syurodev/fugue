//! Hardened lookup of result-column sources (`nullable`, schema, table, column, `relkind`, and
//! partition/inheritance ancestors) on a pooled PostgreSQL connection, never the user's session.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::connect::RawConn;
use crate::pg::params::{parse_pg_text_array, PgCatalogErr, PgTx, RawRow};
use crate::pg::value::{ResultColumn, SourceTable};
use crate::pg::{self, PgSessionState};
use crate::pool::Lease;
use crate::scrub::clean_name;

/// Wall-clock budget for resolving result-column sources so slow catalog locks never stall queries.
pub(crate) const SOURCE_LOOKUP_TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) const PG_COLUMN_SOURCES_SQL: &str = "\
WITH RECURSIVE req(rel, num) AS ( \
  SELECT r.rel, n.num \
  FROM pg_catalog.unnest($1::oid[]) WITH ORDINALITY AS r(rel, ord) \
  JOIN pg_catalog.unnest($2::int2[]) WITH ORDINALITY AS n(num, ord) ON n.ord = r.ord \
), anc(rel, parent) AS ( \
  SELECT inhrelid, inhparent FROM pg_catalog.pg_inherits WHERE inhrelid = ANY($1::oid[]) \
  UNION \
  SELECT a.rel, i.inhparent FROM anc a JOIN pg_catalog.pg_inherits i ON i.inhrelid = a.parent \
) \
SELECT a.attrelid::bigint, a.attnum::int, n.nspname::text, c.relname::text, a.attname::text, \
a.attnotnull, c.relkind::text, \
COALESCE((SELECT pg_catalog.array_agg(n2.nspname::text ORDER BY c2.oid) FROM anc \
  JOIN pg_catalog.pg_class c2 ON c2.oid = anc.parent \
  JOIN pg_catalog.pg_namespace n2 ON n2.oid = c2.relnamespace WHERE anc.rel = a.attrelid), '{}'::text[])::text, \
COALESCE((SELECT pg_catalog.array_agg(c2.relname::text ORDER BY c2.oid) FROM anc \
  JOIN pg_catalog.pg_class c2 ON c2.oid = anc.parent WHERE anc.rel = a.attrelid), '{}'::text[])::text \
FROM req \
JOIN pg_catalog.pg_attribute a ON a.attrelid = req.rel AND a.attnum = req.num AND NOT a.attisdropped \
JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace";

struct ResolvedSource {
    schema: String,
    table: String,
    column: String,
    not_null: bool,
    relkind: String,
    ancestors: Vec<SourceTable>,
}

fn format_oid_array(oids: &[u32]) -> String {
    let mut out = String::from("{");
    for (idx, oid) in oids.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&oid.to_string());
    }
    out.push('}');
    out
}

fn format_i16_array(nums: &[i16]) -> String {
    let mut out = String::from("{");
    for (idx, num) in nums.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&num.to_string());
    }
    out.push('}');
    out
}

fn col_str(row: &RawRow, idx: usize) -> &str {
    row.get(idx).and_then(Option::as_deref).and_then(|b| std::str::from_utf8(b).ok()).unwrap_or("")
}

fn parse_ancestors(schemas_raw: Option<&[u8]>, tables_raw: Option<&[u8]>) -> Result<Vec<SourceTable>, PgCatalogErr> {
    let (Some(sr), Some(tr)) = (schemas_raw, tables_raw) else { return Ok(Vec::new()) };
    let schemas = parse_pg_text_array(sr)?;
    let tables = parse_pg_text_array(tr)?;
    let mut out = Vec::with_capacity(schemas.len().min(tables.len()));
    for (s, t) in schemas.into_iter().zip(tables) {
        out.push(SourceTable { schema: clean_name(&String::from_utf8_lossy(&s)), table: clean_name(&String::from_utf8_lossy(&t)) });
    }
    Ok(out)
}

fn collect_pairs(field_sources: &[(u32, i16)]) -> (Vec<u32>, Vec<i16>) {
    let mut seen = HashSet::new();
    let mut oids = Vec::new();
    let mut nums = Vec::new();
    for &(table_oid, attr_num) in field_sources {
        if table_oid != 0 && attr_num > 0 && seen.insert((table_oid, attr_num)) {
            oids.push(table_oid);
            nums.push(attr_num);
        }
    }
    (oids, nums)
}

pub(crate) fn mark_lookup_failed(columns: &mut [ResultColumn], field_sources: &[(u32, i16)]) {
    for (col, &(table_oid, attr_num)) in columns.iter_mut().zip(field_sources) {
        if table_oid != 0 && attr_num > 0 {
            col.source_lookup_failed = true;
        }
    }
}

/// Resolves source metadata and ancestors for every column with a table OID.
/// Skips the pool entirely when no column carries a table OID.
/// On failure or timeout, sets `source_lookup_failed` on sourced columns without failing the query.
pub(crate) async fn resolve_column_sources(lease: &Lease, columns: &mut [ResultColumn], field_sources: &[(u32, i16)]) {
    let (oids, nums) = collect_pairs(field_sources);
    if oids.is_empty() {
        return;
    }
    let handle = lease.handle();
    let active_key: Arc<Mutex<Option<(i32, i32)>>> = Arc::new(Mutex::new(None));
    let key_cancel = Arc::clone(&active_key);
    let cancel_spec = handle.cancel_spec();
    let oid_arr = format_oid_array(&oids);
    let att_arr = format_i16_array(&nums);
    let max_rows = oids.len().max(1);

    let work = async {
        let mut checked = handle.checkout(false).await.map_err(|_| PgCatalogErr::Unreachable)?;
        let Some(conn) = checked.conn_mut() else { return Err(PgCatalogErr::Unreachable) };
        let RawConn::Postgres { stream, state } = &mut conn.raw else { return Err(PgCatalogErr::Unreachable) };
        let set_key = |st: &PgSessionState| {
            if st.has_backend_key {
                *active_key.lock().unwrap_or_else(PoisonError::into_inner) = Some((st.process_id, st.secret_key));
            }
        };
        set_key(state);
        let mut tx = PgTx::begin_read_only(stream, state).await?;
        let res = tx.query_params(PG_COLUMN_SOURCES_SQL, &[&oid_arr, &att_arr], max_rows).await;
        let idle = match &res {
            Ok(_) => tx.commit().await.unwrap_or(false),
            Err(_) if tx.is_healthy() => tx.rollback().await.unwrap_or(false),
            Err(_) => false,
        };
        *active_key.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if idle {
            checked.return_to_pool();
        } else {
            drop(checked);
        }
        let rows = res?;
        let mut found: HashMap<(u32, i16), ResolvedSource> = HashMap::with_capacity(rows.len());
        for r in rows {
            let Ok(rel) = col_str(&r, 0).parse::<u32>() else { return Err(PgCatalogErr::Unreachable) };
            let Ok(num) = col_str(&r, 1).parse::<i16>() else { return Err(PgCatalogErr::Unreachable) };
            let ancestors = parse_ancestors(r.get(7).and_then(Option::as_deref), r.get(8).and_then(Option::as_deref))?;
            found.insert(
                (rel, num),
                ResolvedSource {
                    schema: clean_name(col_str(&r, 2)),
                    table: clean_name(col_str(&r, 3)),
                    column: clean_name(col_str(&r, 4)),
                    not_null: col_str(&r, 5) == "t",
                    relkind: clean_name(col_str(&r, 6)),
                    ancestors,
                },
            );
        }
        Ok(found)
    };

    let outcome = tokio::select! {
        res = tokio::time::timeout(SOURCE_LOOKUP_TIMEOUT, work) => match res {
            Ok(inner) => inner,
            Err(_) => {
                let key = key_cancel.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some((pid, secret)) = key {
                    let _ = pg::send_cancel_request(cancel_spec.ssh.as_deref(), &cancel_spec.conn, cancel_spec.tls_cfg, pid, secret).await;
                }
                Err(PgCatalogErr::Timeout)
            }
        },
        () = lease.cancelled() => Err(PgCatalogErr::Unreachable),
    };

    match outcome {
        Ok(found) => {
            for (col, &(table_oid, attr_num)) in columns.iter_mut().zip(field_sources) {
                if table_oid == 0 || attr_num <= 0 {
                    continue;
                }
                if let Some(src) = found.get(&(table_oid, attr_num)) {
                    col.nullable = Some(!src.not_null);
                    col.source_schema = src.schema.clone();
                    col.source_table = src.table.clone();
                    col.source_column = src.column.clone();
                    col.source_relkind = src.relkind.clone();
                    col.source_ancestors = src.ancestors.clone();
                } else {
                    col.source_lookup_failed = true;
                }
            }
        }
        Err(_) => mark_lookup_failed(columns, field_sources),
    }
}
