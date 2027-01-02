//! Extended-protocol portal reading, error/notice masking, row formatting, and caps for agent reads.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fugue_platform::errcode::Code;
use postgres_protocol::message::backend::Message;
use postgres_protocol::message::frontend;
use tokio_util::bytes::BytesMut;

use super::plan::{inspect_plan, PlanVerdict};
use super::policy::{AgentLimits, AGENT_BATCH_MAX_ROWS, AGENT_CLOSE_TIMEOUT, AGENT_MAX_MESSAGE_BYTES, REFUSE_SENSITIVE_ERROR};
use super::redact::{
    agent_pattern_valid, cell_raw_text, cut_masked_cell, fit_first_row, json_cost, lineage_overflow_note, mask_text, redacted_column,
    sensitive_mask, AgentTextMask, NOTE_MALFORMED_PATTERN,
};
use super::sources::{resolve_agent_sources, AgentColumnSource};
use super::{AgentColumn, AgentError, AgentResult};
use crate::model::Connection;
use crate::pg::query::{NextRow, PgRowReader, StatementError};
use crate::pg::wire::parse_error_fields;
use crate::pg::PgSessionState;
use crate::pool::Lease;
use crate::testconn::TestStep;
use crate::transport::DbStream;

/// Per-row decode budget so long cells can be masked before cutting to 4 KiB while bounding memory.
const AGENT_MAX_ROW_BYTES: usize = 1 << 20;
const REFUSE_TRUNCATED_ERROR: &str = "the statement failed; the server's message was too long and was withheld";
const REFUSE_TRUNCATED_NOTICE: &str = "[notice withheld: too long]";
const NOTE_FIRST_ROW_TOO_WIDE: &str = "the first row exceeded the response byte limit and could not be shown";

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopReason {
    Complete,
    Capped,
    Error,
}

pub(super) struct ReadCtx<'a> {
    pub(super) conn: &'a Connection,
    pub(super) lease: &'a Lease,
    pub(super) password: &'a [u8],
    pub(super) explain: bool,
    pub(super) is_show: bool,
    pub(super) limits: AgentLimits,
    pub(super) mask: Option<&'a AgentTextMask>,
}

pub(super) struct PortalOutcome {
    pub(super) result: AgentResult,
    pub(super) capped: bool,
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

pub(super) async fn exec_simple_drain(stream: &mut DbStream, state: &mut PgSessionState, sql: &str) -> Result<(), Option<String>> {
    let mut out = BytesMut::new();
    frontend::query(sql, &mut out).map_err(|_| None)?;
    crate::pg::write_buf(stream, &out, TestStep::Query).await.map_err(|_| None)?;
    let mut buf = BytesMut::new();
    let mut sqlstate = None;
    loop {
        let (msg, raw) = crate::pg::read_msg(stream, &mut buf, TestStep::Query).await.map_err(|_| None)?;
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
    if err.message_truncated {
        return AgentError { code: err.error_code, sql_state: err.sql_state.clone(), message: REFUSE_TRUNCATED_ERROR.to_owned() };
    }
    let masked = mask_text(&err.message, mask);
    AgentError { code: err.error_code, sql_state: err.sql_state.clone(), message: cut_bytes(&masked, AGENT_MAX_MESSAGE_BYTES).to_owned() }
}

fn collect_notices(notices: &[String], truncated: &[bool], mask: Option<&AgentTextMask>) -> Vec<String> {
    notices
        .iter()
        .enumerate()
        .map(|(i, n)| {
            if truncated.get(i).copied().unwrap_or(false) {
                REFUSE_TRUNCATED_NOTICE.to_owned()
            } else {
                let masked = mask_text(n, mask);
                cut_bytes(&masked, AGENT_MAX_MESSAGE_BYTES).to_owned()
            }
        })
        .collect()
}

pub(super) async fn read_portal_result(
    stream: &mut DbStream,
    state: &mut PgSessionState,
    sql: &str,
    rctx: &ReadCtx<'_>,
    stmt_sent: &AtomicBool,
) -> PortalOutcome {
    let hide = !rctx.conn.settings.sensitive_columns.is_empty();
    let malformed = rctx.conn.settings.sensitive_columns.iter().any(|p| !agent_pattern_valid(p));
    let mut res = AgentResult { total_rows: -1, ..AgentResult::default() };

    let plan_verdict = if hide && !rctx.explain && !rctx.is_show {
        match inspect_plan(stream, state, rctx.lease, rctx.conn, sql, rctx.password).await {
            Ok(v) => v,
            Err(err) => {
                res.error = Some(format_agent_error(&err, hide, rctx.limits.timeout, rctx.mask));
                return PortalOutcome { result: res, capped: false };
            }
        }
    } else if malformed {
        PlanVerdict { redact_all: true, note: Some(NOTE_MALFORMED_PATTERN) }
    } else {
        PlanVerdict::default()
    };

    stmt_sent.store(true, Ordering::Release);
    let mut reader = match PgRowReader::start_portal(stream, state, sql, &[], rctx.password).await {
        Ok(r) => r,
        Err((saved, _)) => {
            let err = saved.unwrap_or_else(StatementError::unreachable);
            res.error = Some(format_agent_error(&err, hide, rctx.limits.timeout, rctx.mask));
            return PortalOutcome { result: res, capped: false };
        }
    };

    let sources: Vec<AgentColumnSource> = if !reader.done && hide && !rctx.explain && !plan_verdict.redact_all {
        resolve_agent_sources(rctx.lease, &reader.field_sources).await
    } else {
        vec![AgentColumnSource::default(); reader.columns.len()]
    };
    let overflow = sources.iter().any(|s| s.lineage_overflow);
    let masks = if plan_verdict.redact_all { vec![true; reader.columns.len()] } else { sensitive_mask(rctx.conn, &sources, rctx.explain) };
    let mut used = 0usize;
    for col in &reader.columns {
        let name = mask_text(&col.name, rctx.mask);
        used = used.saturating_add(json_cost(&name) + json_cost(&col.type_name));
        res.columns.push(AgentColumn { name, type_name: col.type_name.clone() });
    }

    let stop = fetch_rows(stream, state, &mut reader, rctx, &masks, &mut used, &mut res).await;
    if let Some(note) = plan_verdict.note {
        res.note = Some(note.to_owned());
    } else if overflow {
        res.note = Some(lineage_overflow_note().to_owned());
    }
    if stop == StopReason::Capped {
        res.rows_affected = reader.rows_affected;
        res.has_rows_affected = reader.has_rows_affected;
        if !hide {
            res.notices = collect_notices(&reader.notices, &reader.notices_truncated, rctx.mask);
        }
        return PortalOutcome { result: res, capped: true };
    }
    if !reader.done {
        let _ = tokio::time::timeout(AGENT_CLOSE_TIMEOUT, reader.close_portal(stream, state, rctx.password)).await;
    }
    if let Some(err) = reader.error.take() {
        res.rows.clear();
        res.truncated = false;
        res.error = Some(format_agent_error(&err, hide, rctx.limits.timeout, rctx.mask));
        return PortalOutcome { result: res, capped: false };
    }
    if stop == StopReason::Complete {
        res.total_rows = i64::try_from(res.rows.len()).unwrap_or(i64::MAX);
    }
    res.rows_affected = reader.rows_affected;
    res.has_rows_affected = reader.has_rows_affected;
    if !hide {
        res.notices = collect_notices(&reader.notices, &reader.notices_truncated, rctx.mask);
    }
    PortalOutcome { result: res, capped: false }
}

async fn fetch_rows(
    stream: &mut DbStream,
    state: &mut PgSessionState,
    reader: &mut PgRowReader,
    rctx: &ReadCtx<'_>,
    masks: &[bool],
    used: &mut usize,
    res: &mut AgentResult,
) -> StopReason {
    while !reader.done && !reader.portal_exhausted {
        let want = rctx.limits.rows.saturating_sub(res.rows.len()).saturating_add(1).min(AGENT_BATCH_MAX_ROWS);
        let batch = i32::try_from(want).unwrap_or(1);
        if reader.send_execute_batch(stream, batch).await.is_err() {
            reader.error = Some(StatementError::unreachable());
            return StopReason::Error;
        }
        loop {
            match reader.next_batch_row(stream, state, rctx.password, Some(AGENT_MAX_ROW_BYTES), None).await {
                Ok(NextRow::Row(row)) => {
                    if row.cells.len() != res.columns.len() {
                        reader.error = Some(StatementError::unreachable());
                        return StopReason::Error;
                    }
                    if res.rows.len() >= rctx.limits.rows {
                        res.truncated = true;
                        return StopReason::Capped;
                    }
                    let (out_row, cost, cut) = format_row(&row.cells, &res.columns, masks, rctx.limits.cell_bytes, rctx.mask);
                    if used.saturating_add(cost) > rctx.limits.bytes {
                        res.truncated = true;
                        if res.rows.is_empty() {
                            let rem = rctx.limits.bytes.saturating_sub(*used);
                            match fit_first_row(&out_row, masks, rem) {
                                Some((fitted, fitted_cost)) => {
                                    *used = used.saturating_add(fitted_cost);
                                    res.rows.push(fitted);
                                }
                                None => res.note = Some(NOTE_FIRST_ROW_TOO_WIDE.to_owned()),
                            }
                        }
                        return StopReason::Capped;
                    }
                    *used = used.saturating_add(cost);
                    res.truncated |= cut;
                    res.rows.push(out_row);
                }
                Ok(NextRow::Oversized) => {
                    res.truncated = true;
                    if res.rows.is_empty() && res.note.is_none() {
                        res.note = Some(NOTE_FIRST_ROW_TOO_WIDE.to_owned());
                    }
                    return StopReason::Capped;
                }
                Ok(NextRow::Suspended) => break,
                Ok(NextRow::End) => {
                    if res.rows.len() >= rctx.limits.rows && reader.error.is_some() {
                        res.truncated = true;
                        return StopReason::Capped;
                    }
                    return if reader.error.is_some() { StopReason::Error } else { StopReason::Complete };
                }
                Err(_) => {
                    reader.error = Some(StatementError::unreachable());
                    return StopReason::Error;
                }
            }
        }
    }
    if reader.error.is_some() {
        StopReason::Error
    } else {
        StopReason::Complete
    }
}

fn format_row(
    cells: &[crate::pg::value::DbValue],
    cols: &[AgentColumn],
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
