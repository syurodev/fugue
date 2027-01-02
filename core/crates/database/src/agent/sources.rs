//! Agent-only column source lookup including both ancestors and descendants via `pg_inherits`.
//!
//! Runs on a pooled connection inside a hardened `BEGIN READ ONLY; SET LOCAL search_path = pg_catalog`
//! transaction while the agent's own transaction is still open (so relation locks prevent renames).
//! Fails closed: any error, timeout, missing row, or lineage overflow marks the column `failed`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::connect::RawConn;
use crate::pg::params::{parse_pg_text_array, PgCatalogErr, PgTx, RawRow};
use crate::pg::value::SourceTable;
use crate::pg::{self, PgSessionState};
use crate::pool::Lease;

/// Wall-clock budget for looking up agent column sources and lineage.
pub(crate) const AGENT_SOURCE_TIMEOUT: Duration = Duration::from_secs(3);
/// Maximum ancestors or descendants returned per column before failing closed.
pub(crate) const MAX_AGENT_LINEAGE: usize = 256;

/// Resolves `(rel, attnum)` metadata along with bounded partition/inheritance ancestors
/// (including ancestors of descendants) and descendants using two single-argument
/// `pg_catalog.unnest(...) WITH ORDINALITY` joins.
pub(crate) const PG_AGENT_SOURCES_SQL: &str = "\
WITH RECURSIVE req(rel, num) AS ( \
  SELECT r.rel, n.num \
  FROM pg_catalog.unnest($1::oid[]) WITH ORDINALITY AS r(rel, ord) \
  JOIN pg_catalog.unnest($2::int2[]) WITH ORDINALITY AS n(num, ord) ON n.ord = r.ord \
), anc(rel, parent) AS ( \
  SELECT inhrelid, inhparent FROM pg_catalog.pg_inherits WHERE inhrelid = ANY($1::oid[]) \
  UNION \
  SELECT a.rel, i.inhparent FROM anc a JOIN pg_catalog.pg_inherits i ON i.inhrelid = a.parent \
), desc_rel(rel, child) AS ( \
  SELECT inhparent, inhrelid FROM pg_catalog.pg_inherits WHERE inhparent = ANY($1::oid[]) \
  UNION \
  SELECT d.rel, i.inhrelid FROM desc_rel d JOIN pg_catalog.pg_inherits i ON i.inhparent = d.child \
), desc_anc(rel, parent) AS ( \
  SELECT d.rel, i.inhparent FROM desc_rel d JOIN pg_catalog.pg_inherits i ON i.inhrelid = d.child \
  UNION \
  SELECT da.rel, i.inhparent FROM desc_anc da JOIN pg_catalog.pg_inherits i ON i.inhrelid = da.parent \
), all_anc(rel, parent) AS ( \
  SELECT rel, parent FROM anc \
  UNION \
  SELECT rel, parent FROM desc_anc WHERE parent <> rel \
) \
SELECT a.attrelid::bigint, a.attnum::int, n.nspname::text, c.relname::text, a.attname::text, c.relkind::text, \
COALESCE((SELECT pg_catalog.array_agg(s.nsp) FROM (SELECT n2.nspname::text AS nsp FROM all_anc \
  JOIN pg_catalog.pg_class c2 ON c2.oid = all_anc.parent \
  JOIN pg_catalog.pg_namespace n2 ON n2.oid = c2.relnamespace \
  WHERE all_anc.rel = a.attrelid ORDER BY c2.oid LIMIT $3::int) s), '{}'::text[])::text, \
COALESCE((SELECT pg_catalog.array_agg(s.rel) FROM (SELECT c2.relname::text AS rel FROM all_anc \
  JOIN pg_catalog.pg_class c2 ON c2.oid = all_anc.parent \
  WHERE all_anc.rel = a.attrelid ORDER BY c2.oid LIMIT $3::int) s), '{}'::text[])::text, \
(SELECT pg_catalog.count(*) > $3::int FROM all_anc WHERE all_anc.rel = a.attrelid), \
COALESCE((SELECT pg_catalog.array_agg(s.nsp) FROM (SELECT n2.nspname::text AS nsp FROM desc_rel \
  JOIN pg_catalog.pg_class c2 ON c2.oid = desc_rel.child \
  JOIN pg_catalog.pg_namespace n2 ON n2.oid = c2.relnamespace \
  WHERE desc_rel.rel = a.attrelid ORDER BY c2.oid LIMIT $3::int) s), '{}'::text[])::text, \
COALESCE((SELECT pg_catalog.array_agg(s.rel) FROM (SELECT c2.relname::text AS rel FROM desc_rel \
  JOIN pg_catalog.pg_class c2 ON c2.oid = desc_rel.child \
  WHERE desc_rel.rel = a.attrelid ORDER BY c2.oid LIMIT $3::int) s), '{}'::text[])::text, \
(SELECT pg_catalog.count(*) > $3::int FROM desc_rel WHERE desc_rel.rel = a.attrelid) \
FROM req \
JOIN pg_catalog.pg_attribute a ON a.attrelid = req.rel AND a.attnum = req.num AND NOT a.attisdropped \
JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace";

/// Resolved source metadata for one result column of an agent query.
#[derive(Clone, Debug, Default)]
pub(crate) struct AgentColumnSource {
    pub(crate) schema: String,
    pub(crate) table: String,
    pub(crate) column: String,
    pub(crate) relkind: String,
    pub(crate) ancestors: Vec<SourceTable>,
    pub(crate) descendants: Vec<SourceTable>,
    /// True when the lookup failed, timed out, returned no row, or hit the lineage bound.
    pub(crate) failed: bool,
    /// True specifically when ancestor/descendant lineage exceeded [`MAX_AGENT_LINEAGE`].
    pub(crate) lineage_overflow: bool,
}

fn format_array<T: ToString>(items: &[T]) -> String {
    let mut out = String::from("{");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&item.to_string());
    }
    out.push('}');
    out
}

fn col_str(row: &RawRow, idx: usize) -> &str {
    row.get(idx).and_then(Option::as_deref).and_then(|b| std::str::from_utf8(b).ok()).unwrap_or("")
}

fn parse_tables(schemas_raw: Option<&[u8]>, tables_raw: Option<&[u8]>) -> Result<Vec<SourceTable>, PgCatalogErr> {
    let (Some(sr), Some(tr)) = (schemas_raw, tables_raw) else { return Ok(Vec::new()) };
    let schemas = parse_pg_text_array(sr)?;
    let tables = parse_pg_text_array(tr)?;
    if schemas.len() != tables.len() {
        return Err(PgCatalogErr::Unreachable);
    }
    let mut out = Vec::with_capacity(schemas.len());
    for (s, t) in schemas.into_iter().zip(tables) {
        let (Ok(schema), Ok(table)) = (String::from_utf8(s), String::from_utf8(t)) else {
            return Err(PgCatalogErr::Unreachable);
        };
        out.push(SourceTable { schema, table });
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

fn failed_sources(len: usize) -> Vec<AgentColumnSource> {
    vec![AgentColumnSource { failed: true, ..AgentColumnSource::default() }; len]
}

fn parse_source_row(r: &RawRow) -> Result<((u32, i16), AgentColumnSource), PgCatalogErr> {
    let rel = col_str(r, 0).parse::<u32>().map_err(|_| PgCatalogErr::Unreachable)?;
    let num = col_str(r, 1).parse::<i16>().map_err(|_| PgCatalogErr::Unreachable)?;
    let anc_over = col_str(r, 8) == "t";
    let desc_over = col_str(r, 11) == "t";
    if anc_over || desc_over {
        return Ok(((rel, num), AgentColumnSource { failed: true, lineage_overflow: true, ..AgentColumnSource::default() }));
    }
    let ancestors = parse_tables(r.get(6).and_then(Option::as_deref), r.get(7).and_then(Option::as_deref))?;
    let descendants = parse_tables(r.get(9).and_then(Option::as_deref), r.get(10).and_then(Option::as_deref))?;
    Ok((
        (rel, num),
        AgentColumnSource {
            schema: col_str(r, 2).to_owned(),
            table: col_str(r, 3).to_owned(),
            column: col_str(r, 4).to_owned(),
            relkind: col_str(r, 5).to_owned(),
            ancestors,
            descendants,
            failed: false,
            lineage_overflow: false,
        },
    ))
}

/// Resolves source metadata, ancestors, and descendants for every result column on a pooled
/// connection. Columns with no table OID come back empty with `failed = false`; any lookup error,
/// timeout, missing row, or lineage overflow marks the column `failed = true`.
pub(crate) async fn resolve_agent_sources(lease: &Lease, field_sources: &[(u32, i16)]) -> Vec<AgentColumnSource> {
    let (oids, nums) = collect_pairs(field_sources);
    if oids.is_empty() {
        return vec![AgentColumnSource::default(); field_sources.len()];
    }
    let handle = lease.handle();
    let active_key: Arc<Mutex<Option<(i32, i32)>>> = Arc::new(Mutex::new(None));
    let key_cancel = Arc::clone(&active_key);
    let cancel_spec = handle.cancel_spec();
    let oid_arr = format_array(&oids);
    let att_arr = format_array(&nums);
    let lineage_cap = MAX_AGENT_LINEAGE.to_string();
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
        tx.try_disable_jit().await?;
        let res = tx.query_params(PG_AGENT_SOURCES_SQL, &[&oid_arr, &att_arr, &lineage_cap], max_rows).await;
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
        let mut found = HashMap::with_capacity(rows.len());
        for r in &rows {
            let (k, src) = parse_source_row(r)?;
            found.insert(k, src);
        }
        Ok::<_, PgCatalogErr>(found)
    };

    let outcome = tokio::select! {
        res = tokio::time::timeout(AGENT_SOURCE_TIMEOUT, work) => match res {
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

    let Ok(found) = outcome else {
        return failed_sources(field_sources.len());
    };
    field_sources
        .iter()
        .map(|&(oid, attr)| {
            if oid == 0 || attr <= 0 {
                return AgentColumnSource::default();
            }
            found.get(&(oid, attr)).cloned().unwrap_or_else(|| AgentColumnSource { failed: true, ..AgentColumnSource::default() })
        })
        .collect()
}
