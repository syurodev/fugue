//! Execution of one agent read statement on a brand-new dedicated PostgreSQL connection.
//!
//! Enforces concurrency limit (8), connection trust (`client_encoding=UTF8`,
//! `standard_conforming_strings=on`), role check (layer 4b), `BEGIN READ ONLY` + `SET LOCAL
//! statement_timeout` (layer 4), extended-protocol portal batching with row/byte/cell caps
//! (layer 5), fail-closed masking while the transaction is still open (layer 6), rollback +
//! terminate, and history recording with `by_agent = true`.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use postgres_protocol::message::backend::Message;
use postgres_protocol::message::frontend;
use tokio_util::bytes::BytesMut;
use tokio_util::sync::CancellationToken;

use super::policy::{
    refuse, AgentLimits, AGENT_BATCH_MAX_ROWS, AGENT_CLOSE_TIMEOUT, AGENT_HOST_GRACE, AGENT_MAX_MESSAGE_BYTES, REFUSE_LOCKED_OR_ENDED,
    REFUSE_SENSITIVE_ERROR, REFUSE_UNTRUSTED,
};
use super::redact::{cell_raw_text, cut_masked_cell, mask_text, redacted_column, sensitive_mask, AgentTextMask};
use super::role::check_pg_role;
use super::sources::{resolve_agent_sources, AgentColumnSource};
use super::{AgentColumn, AgentError, AgentResult};
use crate::connect::RawConn;
use crate::history::Run;
use crate::model::Connection;
use crate::pg::query::{NextRow, PgRowReader, StatementError};
use crate::pg::wire::parse_error_fields;
use crate::pg::{self, read_msg, write_buf, PgSessionState};
use crate::pool::Lease;
use crate::service::Database;
use crate::testconn::TestStep;
use crate::transport::DbStream;

pub(crate) struct AgentExecReq<'a> {
    pub(crate) conn: &'a Connection,
    pub(crate) workspace_id: &'a str,
    pub(crate) sql: &'a str,
    pub(crate) explain: bool,
    pub(crate) limits: AgentLimits,
    pub(crate) mask: Option<AgentTextMask>,
    pub(crate) cancel: CancellationToken,
}

fn json_cost(s: &str) -> usize {
    serde_json::to_string(s).map_or_else(|_| s.len().saturating_mul(6), |j| j.len())
}

fn cut_bytes(s: &str, limit: usize) -> &str {
    if s.len() <= limit {
        return s;
    }
    let mut cut = limit;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

async fn exec_simple_drain(stream: &mut DbStream, state: &mut PgSessionState, sql: &str) -> Result<(), Option<String>> {
    let mut out = BytesMut::new();
    frontend::query(sql, &mut out).map_err(|_| None)?;
    write_buf(stream, &out, TestStep::Query).await.map_err(|_| None)?;
    let mut buf = BytesMut::new();
    let mut sqlstate = None;
    loop {
        let (msg, raw) = read_msg(stream, &mut buf, TestStep::Query).await.map_err(|_| None)?;
        match msg {
            Message::ErrorResponse(_) => {
                if sqlstate.is_none() {
                    sqlstate = Some(parse_error_fields(&raw).sqlstate);
                }
            }
            Message::ReadyForQuery(rfq) => {
                state.tx_status = rfq.status();
                break;
            }
            Message::ParameterStatus(ps) => {
                if let (Ok(name), Ok(val)) = (ps.name(), ps.value()) {
                    state.apply_parameter_status(name, val);
                }
            }
            _ => {}
        }
    }
    if let Some(code) = sqlstate {
        return Err(Some(code));
    }
    Ok(())
}

fn format_agent_error(err: &StatementError, hide: bool, timeout: Duration, mask: Option<&AgentTextMask>) -> AgentError {
    if err.error_code == Code::Canceled || err.error_code == Code::DatabaseTimeout || err.sql_state == "57014" {
        return AgentError {
            code: Code::DatabaseTimeout,
            sql_state: err.sql_state.clone(),
            message: format!("the statement ran longer than the {} second limit", timeout.as_secs()),
        };
    }
    if hide {
        return AgentError { code: err.error_code, sql_state: err.sql_state.clone(), message: REFUSE_SENSITIVE_ERROR.to_owned() };
    }
    AgentError {
        code: err.error_code,
        sql_state: err.sql_state.clone(),
        message: mask_text(cut_bytes(&err.message, AGENT_MAX_MESSAGE_BYTES), mask),
    }
}

struct ReadCtx<'a> {
    conn: &'a Connection,
    lease: &'a Lease,
    password: &'a [u8],
    explain: bool,
    limits: AgentLimits,
    mask: Option<&'a AgentTextMask>,
}

async fn read_portal_result(stream: &mut DbStream, state: &mut PgSessionState, sql: &str, rctx: &ReadCtx<'_>) -> AgentResult {
    let hide = !rctx.conn.settings.sensitive_columns.is_empty();
    let mut res = AgentResult { total_rows: -1, ..AgentResult::default() };
    let mut reader = match PgRowReader::start_portal(stream, state, sql, rctx.password).await {
        Ok(r) => r,
        Err((saved, _)) => {
            let err = saved.unwrap_or_else(StatementError::unreachable);
            res.error = Some(format_agent_error(&err, hide, rctx.limits.timeout, rctx.mask));
            return res;
        }
    };

    let sources: Vec<AgentColumnSource> = if !reader.done && !rctx.conn.settings.sensitive_columns.is_empty() && !rctx.explain {
        resolve_agent_sources(rctx.lease, &reader.field_sources).await
    } else {
        vec![AgentColumnSource::default(); reader.columns.len()]
    };
    let masks = sensitive_mask(rctx.conn, &sources, rctx.explain);
    let mut used = 0usize;
    for col in &reader.columns {
        let name = mask_text(&col.name, rctx.mask);
        used = used.saturating_add(json_cost(&name) + json_cost(&col.type_name));
        res.columns.push(AgentColumn { name, type_name: col.type_name.clone() });
    }

    let stopped = fetch_rows(stream, state, &mut reader, rctx, &masks, &mut used, &mut res).await;
    if !reader.done {
        let _ = tokio::time::timeout(AGENT_CLOSE_TIMEOUT, reader.close_portal(stream, state, rctx.password)).await;
    }
    if let Some(err) = reader.error.take() {
        res.rows.clear();
        res.truncated = false;
        res.error = Some(format_agent_error(&err, hide, rctx.limits.timeout, rctx.mask));
        return res;
    }
    if !stopped {
        res.total_rows = i64::try_from(res.rows.len()).unwrap_or(i64::MAX);
    }
    res.rows_affected = reader.rows_affected;
    res.has_rows_affected = reader.has_rows_affected;
    if !hide {
        res.notices = reader.notices.into_iter().map(|n| mask_text(&n, rctx.mask)).collect();
    }
    res
}

/// Per-row decode budget so long cells can be masked before cutting to 4 KiB while bounding memory.
const AGENT_MAX_ROW_BYTES: usize = 1 << 20;

async fn fetch_rows(
    stream: &mut DbStream,
    state: &mut PgSessionState,
    reader: &mut PgRowReader,
    rctx: &ReadCtx<'_>,
    masks: &[bool],
    used: &mut usize,
    res: &mut AgentResult,
) -> bool {
    while !reader.done && !reader.portal_exhausted {
        let want = rctx.limits.rows.saturating_sub(res.rows.len()).saturating_add(1).min(AGENT_BATCH_MAX_ROWS);
        let batch = i32::try_from(want).unwrap_or(1);
        if reader.send_execute_batch(stream, batch).await.is_err() {
            reader.error = Some(StatementError::unreachable());
            return true;
        }
        loop {
            match reader.next_batch_row(stream, state, rctx.password, Some(AGENT_MAX_ROW_BYTES), None).await {
                Ok(NextRow::Row(row)) => {
                    if res.rows.len() >= rctx.limits.rows {
                        res.truncated = true;
                        return true;
                    }
                    let (out_row, cost, cut) = format_row(&row.cells, &reader.columns, masks, rctx.limits.cell_bytes, rctx.mask);
                    if used.saturating_add(cost) > rctx.limits.bytes {
                        res.truncated = true;
                        return true;
                    }
                    *used = used.saturating_add(cost);
                    res.truncated |= cut;
                    res.rows.push(out_row);
                }
                Ok(NextRow::Oversized) => {
                    res.truncated = true;
                    return true;
                }
                Ok(NextRow::Suspended) => break,
                Ok(NextRow::End) => return false,
                Err(_) => {
                    reader.error = Some(StatementError::unreachable());
                    return true;
                }
            }
        }
    }
    false
}

fn format_row(
    cells: &[crate::pg::value::DbValue],
    cols: &[crate::pg::value::ResultColumn],
    masks: &[bool],
    cell_limit: usize,
    mask: Option<&AgentTextMask>,
) -> (Vec<Option<String>>, usize, bool) {
    let mut out = Vec::with_capacity(cells.len());
    let mut cost = 2usize;
    let mut cut_any = false;
    for (i, v) in cells.iter().enumerate() {
        let cell = if masks.get(i).copied().unwrap_or(false) {
            Some(redacted_column(&cols[i].name))
        } else if v.kind == crate::pg::value::DbValueKind::Null {
            None
        } else {
            let raw = cell_raw_text(v);
            let (masked, cut) = cut_masked_cell(&raw, v.truncated, cell_limit, mask);
            cut_any |= cut;
            Some(masked)
        };
        cost = cost.saturating_add(1 + cell.as_deref().map_or(4, json_cost));
        out.push(cell);
    }
    (out, cost, cut_any)
}

async fn finish_conn(mut stream: DbStream, tx_open: bool, forward: Option<crate::ports::TunnelForward>) {
    if tx_open {
        let mut st = PgSessionState::default();
        let _ = tokio::time::timeout(AGENT_CLOSE_TIMEOUT, exec_simple_drain(&mut stream, &mut st, "ROLLBACK")).await;
    }
    let _ = tokio::time::timeout(AGENT_CLOSE_TIMEOUT, pg::terminate_conn(&mut stream)).await;
    drop(stream);
    drop(forward);
}

/// Runs one agent PostgreSQL statement on a fresh dedicated connection, closing it afterward.
pub(crate) async fn exec_agent_pg(db: &Arc<Database>, req: AgentExecReq<'_>) -> Result<AgentResult, Error> {
    let _permit = Arc::clone(&db.agent_slots)
        .try_acquire_owned()
        .map_err(|_| Error::new(Code::Unavailable, "too many agent database statements are running; try again shortly"))?;
    let lease = db.acquire(&req.conn.id, req.workspace_id).await?;
    let (db_conn, spec) = lease.handle().open_dedicated(&req.cancel).await?;
    let (mut stream, mut state, forward) = match db_conn.raw {
        RawConn::Postgres { stream, state } => (stream, state, db_conn.forward),
        RawConn::MySql { .. } => return Err(refuse("MySQL is not supported yet for agent database tools")),
    };
    if !state.is_trusted() {
        finish_conn(stream, false, forward).await;
        return Err(refuse(REFUSE_UNTRUSTED));
    }
    let role_note = match check_pg_role(&mut stream, &mut state, &req.conn.settings.env_label).await {
        Ok(note) => note,
        Err(err) => {
            finish_conn(stream, false, forward).await;
            return Err(err);
        }
    };

    let ms = req.limits.timeout.as_millis();
    let begin_sql = format!("BEGIN READ ONLY; SET LOCAL statement_timeout = '{ms}ms'");
    if exec_simple_drain(&mut stream, &mut state, &begin_sql).await.is_err() {
        finish_conn(stream, state.tx_status != b'I', forward).await;
        return Err(Error::new(Code::DatabaseUnreachable, "could not prepare the agent database transaction"));
    }

    let password = lease.handle().password().unwrap_or_default();
    let (has_key, pid, secret) = (state.has_backend_key, state.process_id, state.secret_key);
    let started_at = db.parts.clock.now();
    let deadline = req.limits.timeout.saturating_add(AGENT_HOST_GRACE);
    let rctx =
        ReadCtx { conn: req.conn, lease: &lease, password: &password, explain: req.explain, limits: req.limits, mask: req.mask.as_ref() };

    let wait_res = tokio::select! {
        res = tokio::time::timeout(deadline, read_portal_result(&mut stream, &mut state, req.sql, &rctx)) => match res {
            Ok(out) => Ok(out),
            Err(_) => Err(Error::new(Code::DatabaseTimeout, "the statement timed out")),
        },
        () = lease.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
        () = req.cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
    };

    let duration = db.parts.clock.now().duration_since(started_at).unwrap_or(Duration::ZERO);
    let tx_open = state.tx_status != b'I';
    match wait_res {
        Ok(mut result) => {
            finish_conn(stream, tx_open, forward).await;
            let err_code = result.error.as_ref().map(|e| e.code.as_str()).unwrap_or("");
            let rows = if result.has_rows_affected { result.rows_affected } else { i64::try_from(result.rows.len()).unwrap_or(i64::MAX) };
            db.record(req.conn, Run { sql: req.sql, started_at, duration, rows, error_code: err_code, by_agent: true }).await;
            if lease.handle().is_cancelled() || req.cancel.is_cancelled() {
                return Err(refuse(REFUSE_LOCKED_OR_ENDED));
            }
            result.role_note = role_note;
            Ok(result)
        }
        Err(err) => {
            drop(stream);
            drop(forward);
            if has_key {
                let _ = pg::send_cancel_request(spec.ssh.as_deref(), &spec.conn, spec.tls_cfg, pid, secret).await;
            }
            db.record(req.conn, Run { sql: req.sql, started_at, duration, rows: 0, error_code: err.code().as_str(), by_agent: true }).await;
            Err(err)
        }
    }
}
