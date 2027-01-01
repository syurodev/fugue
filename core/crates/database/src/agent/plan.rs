//! Pre-execution plan inspection for agent queries on connections with sensitive patterns.
//!
//! Runs a host-written `EXPLAIN (VERBOSE, FORMAT JSON)` inside a savepoint of the agent's open
//! `BEGIN READ ONLY` transaction (never returned to the caller). If any scanned relation or its
//! inheritance/partition family holds a sensitive column, values may be shown only when the plan
//! reads that single relation family through an allow-listed set of operators.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::redact::{agent_column_sensitive, agent_pattern_valid};
use super::sources::{AGENT_SOURCE_TIMEOUT, MAX_AGENT_LINEAGE};
use crate::connect::RawConn;
use crate::model::Connection;
use crate::pg::params::{parse_pg_text_array, PgCatalogErr, PgTx, RawRow};
use crate::pg::query::{NextRow, StatementError};
use crate::pg::PgSessionState;
use crate::pool::Lease;
use crate::transport::DbStream;

/// Maximum JSON plan bytes retained from `EXPLAIN (VERBOSE, FORMAT JSON)`.
const MAX_PLAN_BYTES: usize = 2 << 20;
/// Maximum distinct scanned relations accepted for family lookup before failing closed.
const MAX_PLAN_SCANS: usize = 64;
/// Maximum rows accepted from [`PG_AGENT_PLAN_RELS_SQL`] before failing closed.
const MAX_PLAN_REL_ROWS: usize = 4096;

/// Resolves each scanned `(schema, relname)` to its full inheritance/partition family
/// (`{rel} ∪ anc ∪ desc_rel ∪ desc_anc`), ancestor OIDs, overflow flag, and member column names.
pub(crate) const PG_AGENT_PLAN_RELS_SQL: &str = "\
WITH RECURSIVE req(ord, nsp, rel) AS ( \
  SELECT s.ord::int, s.nsp, r.rel \
  FROM pg_catalog.unnest($1::text[]) WITH ORDINALITY AS s(nsp, ord) \
  JOIN pg_catalog.unnest($2::text[]) WITH ORDINALITY AS r(rel, ord) ON r.ord = s.ord \
), resolved(ord, oid) AS ( \
  SELECT q.ord, c.oid \
  FROM req q \
  JOIN pg_catalog.pg_namespace n ON n.nspname = q.nsp \
  JOIN pg_catalog.pg_class c ON c.relnamespace = n.oid AND c.relname = q.rel \
), anc(root, oid) AS ( \
  SELECT r.oid, i.inhparent FROM resolved r JOIN pg_catalog.pg_inherits i ON i.inhrelid = r.oid \
  UNION \
  SELECT a.root, i.inhparent FROM anc a JOIN pg_catalog.pg_inherits i ON i.inhrelid = a.oid \
), desc_rel(root, oid) AS ( \
  SELECT r.oid, i.inhrelid FROM resolved r JOIN pg_catalog.pg_inherits i ON i.inhparent = r.oid \
  UNION \
  SELECT d.root, i.inhrelid FROM desc_rel d JOIN pg_catalog.pg_inherits i ON i.inhparent = d.oid \
), desc_anc(root, oid) AS ( \
  SELECT d.root, i.inhparent FROM desc_rel d JOIN pg_catalog.pg_inherits i ON i.inhrelid = d.oid \
  UNION \
  SELECT da.root, i.inhparent FROM desc_anc da JOIN pg_catalog.pg_inherits i ON i.inhrelid = da.oid \
), fam(root, oid) AS ( \
  SELECT oid, oid FROM resolved \
  UNION SELECT root, oid FROM anc \
  UNION SELECT root, oid FROM desc_rel \
  UNION SELECT root, oid FROM desc_anc \
), over_lim(root, is_over) AS ( \
  SELECT f.root, pg_catalog.count(*) > $3::int FROM fam f GROUP BY f.root \
), fam_rn(root, oid, rn) AS ( \
  SELECT root, oid, pg_catalog.row_number() OVER (PARTITION BY oid ORDER BY root) FROM fam \
) \
SELECT r.ord, r.oid::bigint, o.is_over, \
  COALESCE((SELECT pg_catalog.array_agg(a.oid::bigint) FROM anc a WHERE a.root = r.oid), '{}'::bigint[])::text, \
  f.oid::bigint, n.nspname::text, c.relname::text, \
  CASE WHEN f.rn = 1 THEN \
    COALESCE((SELECT pg_catalog.array_agg(att.attname::text) FROM pg_catalog.pg_attribute att \
              WHERE att.attrelid = f.oid AND att.attnum > 0 AND NOT att.attisdropped), '{}'::text[])::text \
  ELSE NULL END \
FROM resolved r \
JOIN over_lim o ON o.root = r.oid \
LEFT JOIN fam_rn f ON f.root = r.oid AND NOT o.is_over \
LEFT JOIN pg_catalog.pg_class c ON c.oid = f.oid \
LEFT JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
ORDER BY r.ord, f.oid";

/// Outcome of inspecting a query's execution plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlanVerdict {
    pub(crate) redact_all: bool,
    pub(crate) lineage_overflow: bool,
}

/// Structural summary extracted from a PostgreSQL `FORMAT JSON` plan tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlanCheck {
    pub(crate) scans: Vec<(String, String)>,
    pub(crate) has_disallowed: bool,
    pub(crate) has_duplicate_scan: bool,
}

const ALLOWED_NODES: &[&str] = &[
    "Append",
    "Merge Append",
    "Sort",
    "Incremental Sort",
    "Limit",
    "Result",
    "Aggregate",
    "Group",
    "Unique",
    "WindowAgg",
    "Gather",
    "Gather Merge",
    "Bitmap Index Scan",
    "BitmapAnd",
    "BitmapOr",
];
const SCAN_NODES: &[&str] = &["Seq Scan", "Index Scan", "Index Only Scan", "Bitmap Heap Scan", "Tid Scan", "Tid Range Scan", "Sample Scan"];

fn walk_plan_node(node: &Value, out: &mut PlanCheck, seen: &mut HashSet<(String, String)>) {
    let Some(obj) = node.as_object() else {
        out.has_disallowed = true;
        return;
    };
    if obj.contains_key("Subplan Name") || matches!(obj.get("Parent Relationship").and_then(Value::as_str), Some("SubPlan" | "InitPlan")) {
        out.has_disallowed = true;
    }
    let Some(node_type) = obj.get("Node Type").and_then(Value::as_str) else {
        out.has_disallowed = true;
        return;
    };
    if SCAN_NODES.contains(&node_type) {
        let (Some(schema), Some(rel)) = (obj.get("Schema").and_then(Value::as_str), obj.get("Relation Name").and_then(Value::as_str))
        else {
            out.has_disallowed = true;
            return;
        };
        let key = (schema.to_owned(), rel.to_owned());
        if !seen.insert(key.clone()) {
            out.has_duplicate_scan = true;
        } else {
            out.scans.push(key);
        }
    } else if !ALLOWED_NODES.contains(&node_type) {
        out.has_disallowed = true;
    }
    if let Some(children) = obj.get("Plans").and_then(Value::as_array) {
        for child in children {
            walk_plan_node(child, out, seen);
        }
    }
}

/// Parses and walks an `EXPLAIN (VERBOSE, FORMAT JSON)` document. Returns `None` when the JSON
/// does not have the expected top-level array/object/`Plan` shape.
pub(crate) fn evaluate_plan_json(raw: &str) -> Option<PlanCheck> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let root = val.as_array()?.first()?.as_object()?.get("Plan")?;
    let mut check = PlanCheck::default();
    let mut seen = HashSet::new();
    walk_plan_node(root, &mut check, &mut seen);
    Some(check)
}

fn quote_pg_text_array(items: &[&str]) -> String {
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

fn parse_oid_array(raw: Option<&[u8]>) -> Result<HashSet<u64>, PgCatalogErr> {
    let Some(bytes) = raw else { return Ok(HashSet::new()) };
    let text = std::str::from_utf8(bytes).map_err(|_| PgCatalogErr::Unreachable)?;
    let inner = text.strip_prefix('{').and_then(|s| s.strip_suffix('}')).ok_or(PgCatalogErr::Unreachable)?;
    if inner.is_empty() {
        return Ok(HashSet::new());
    }
    let mut out = HashSet::new();
    for part in inner.split(',') {
        out.insert(part.parse::<u64>().map_err(|_| PgCatalogErr::Unreachable)?);
    }
    Ok(out)
}

fn col_str(row: &RawRow, idx: usize) -> &str {
    row.get(idx).and_then(Option::as_deref).and_then(|b| std::str::from_utf8(b).ok()).unwrap_or("")
}

#[derive(Default)]
struct RelFamily {
    oid: u64,
    anc_oids: HashSet<u64>,
    member_oids: Vec<u64>,
}

fn same_single_family(fams: &[RelFamily]) -> bool {
    if fams.len() <= 1 {
        return true;
    }
    let mut common = fams[0].anc_oids.clone();
    common.insert(fams[0].oid);
    for fam in &fams[1..] {
        if fam.anc_oids.contains(&fams[0].oid) || fams[0].anc_oids.contains(&fam.oid) {
            continue;
        }
        if common.is_disjoint(&fam.anc_oids) {
            return false;
        }
        common.retain(|o| fam.anc_oids.contains(o));
    }
    true
}

async fn resolve_plan_families(lease: &Lease, check: &PlanCheck, patterns: &[String]) -> PlanVerdict {
    let scans = &check.scans;
    if scans.len() > MAX_PLAN_SCANS {
        return PlanVerdict { redact_all: true, lineage_overflow: true };
    }
    let schemas: Vec<&str> = scans.iter().map(|(s, _)| s.as_str()).collect();
    let rels: Vec<&str> = scans.iter().map(|(_, r)| r.as_str()).collect();
    let schema_arr = quote_pg_text_array(&schemas);
    let rel_arr = quote_pg_text_array(&rels);
    let cap = MAX_AGENT_LINEAGE.to_string();

    let handle = lease.handle();
    let work = async {
        let mut checked = handle.checkout(false).await.map_err(|_| PgCatalogErr::Unreachable)?;
        let Some(conn) = checked.conn_mut() else { return Err(PgCatalogErr::Unreachable) };
        let RawConn::Postgres { stream, state } = &mut conn.raw else { return Err(PgCatalogErr::Unreachable) };
        let mut tx = PgTx::begin_read_only(stream, state).await?;
        let res = tx.query_params(PG_AGENT_PLAN_RELS_SQL, &[&schema_arr, &rel_arr, &cap], MAX_PLAN_REL_ROWS).await;
        let idle = match &res {
            Ok(_) => tx.commit().await.unwrap_or(false),
            Err(_) if tx.is_healthy() => tx.rollback().await.unwrap_or(false),
            Err(_) => false,
        };
        if idle {
            checked.return_to_pool();
        }
        res
    };

    let rows = match tokio::select! {
        res = tokio::time::timeout(AGENT_SOURCE_TIMEOUT, work) => res.ok().and_then(Result::ok),
        () = lease.cancelled() => None,
    } {
        Some(r) => r,
        None => return PlanVerdict { redact_all: true, lineage_overflow: false },
    };
    if rows.len() >= MAX_PLAN_REL_ROWS {
        return PlanVerdict { redact_all: true, lineage_overflow: true };
    }

    let mut fams: HashMap<usize, RelFamily> = HashMap::new();
    let mut any_sensitive = false;
    for r in &rows {
        let Ok(ord) = col_str(r, 0).parse::<usize>() else { return PlanVerdict { redact_all: true, lineage_overflow: false } };
        let Ok(oid) = col_str(r, 1).parse::<u64>() else { return PlanVerdict { redact_all: true, lineage_overflow: false } };
        let overflow = col_str(r, 2) == "t";
        if overflow {
            return PlanVerdict { redact_all: true, lineage_overflow: true };
        }
        let entry = fams.entry(ord).or_insert_with(|| RelFamily {
            oid,
            anc_oids: parse_oid_array(r.get(3).and_then(Option::as_deref)).unwrap_or_default(),
            member_oids: Vec::new(),
        });
        if let Ok(member_oid) = col_str(r, 4).parse::<u64>() {
            entry.member_oids.push(member_oid);
            if let Some(Some(atts_raw)) = r.get(7) {
                let nsp = col_str(r, 5);
                let rel = col_str(r, 6);
                let is_sens = match parse_pg_text_array(atts_raw) {
                    Ok(atts) => atts.iter().any(|a| match std::str::from_utf8(a) {
                        Ok(col) => agent_column_sensitive(patterns, nsp, rel, col),
                        Err(_) => true,
                    }),
                    Err(_) => true,
                };
                any_sensitive |= is_sens;
            }
        }
    }
    if fams.len() < scans.len() {
        return PlanVerdict { redact_all: true, lineage_overflow: false };
    }
    if !any_sensitive {
        return PlanVerdict { redact_all: false, lineage_overflow: false };
    }
    if check.has_disallowed || check.has_duplicate_scan {
        return PlanVerdict { redact_all: true, lineage_overflow: false };
    }
    let fam_list: Vec<RelFamily> = fams.into_values().collect();
    PlanVerdict { redact_all: !same_single_family(&fam_list), lineage_overflow: false }
}

async fn run_explain_json(
    stream: &mut DbStream,
    state: &mut PgSessionState,
    sql: &str,
    password: &[u8],
) -> Result<Option<String>, StatementError> {
    if super::read::exec_simple_drain(stream, state, "SAVEPOINT _fugue_plan").await.is_err() {
        return Ok(None);
    }
    let explain_sql = format!("EXPLAIN (VERBOSE, FORMAT JSON) {sql}");
    let mut reader = match crate::pg::query::PgRowReader::start(stream, state, &explain_sql, password).await {
        Ok(r) => r,
        Err((saved, _)) => {
            if state.tx_status == b'E' {
                let _ =
                    super::read::exec_simple_drain(stream, state, "ROLLBACK TO SAVEPOINT _fugue_plan; RELEASE SAVEPOINT _fugue_plan").await;
            }
            if let Some(err) = saved.filter(|e| e.sql_state == "57014") {
                return Err(err);
            }
            return Ok(None);
        }
    };
    let mut json = String::new();
    let mut oversized = false;
    while !reader.done {
        match reader.next_row(stream, state, password, Some(MAX_PLAN_BYTES), None).await {
            Ok(NextRow::Row(row)) => {
                if let Some(cell) = row.cells.first() {
                    if json.len().saturating_add(cell.text.len()) > MAX_PLAN_BYTES {
                        oversized = true;
                    } else {
                        json.push_str(&cell.text);
                    }
                }
            }
            Ok(NextRow::Oversized) => oversized = true,
            Ok(NextRow::End) | Ok(NextRow::Suspended) => break,
            Err(_) => {
                oversized = true;
                break;
            }
        }
    }
    let sp_cmd = if state.tx_status == b'E' {
        "ROLLBACK TO SAVEPOINT _fugue_plan; RELEASE SAVEPOINT _fugue_plan"
    } else {
        "RELEASE SAVEPOINT _fugue_plan"
    };
    let _ = super::read::exec_simple_drain(stream, state, sp_cmd).await;
    if let Some(err) = reader.error.take() {
        if err.sql_state == "57014" {
            return Err(err);
        }
        return Ok(None);
    }
    if oversized || json.is_empty() {
        return Ok(None);
    }
    Ok(Some(json))
}

/// Inspects the plan of `sql` before execution. Fails closed (`redact_all = true`) if any
/// pattern is malformed, if the plan cannot be obtained or parsed, or if a sensitive relation is
/// read alongside any disallowed node, duplicate scan, or second relation family.
pub(crate) async fn inspect_plan(
    stream: &mut DbStream,
    state: &mut PgSessionState,
    lease: &Lease,
    conn: &Connection,
    sql: &str,
    password: &[u8],
) -> Result<PlanVerdict, StatementError> {
    let patterns = &conn.settings.sensitive_columns;
    if patterns.is_empty() {
        return Ok(PlanVerdict::default());
    }
    if patterns.iter().any(|p| !agent_pattern_valid(p)) {
        return Ok(PlanVerdict { redact_all: true, lineage_overflow: false });
    }
    let Some(json) = run_explain_json(stream, state, sql, password).await? else {
        return Ok(PlanVerdict { redact_all: true, lineage_overflow: false });
    };
    let Some(check) = evaluate_plan_json(&json) else {
        return Ok(PlanVerdict { redact_all: true, lineage_overflow: false });
    };
    if check.scans.is_empty() {
        return Ok(PlanVerdict::default());
    }
    Ok(resolve_plan_families(lease, &check, patterns).await)
}
