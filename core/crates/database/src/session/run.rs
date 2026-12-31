//! Execution of one `RunQuery` run inside the owning `SessionActor` task.
//!
//! Enforces prod warning checks (initial + per-statement, Rule 7), cancel propagation across
//! statements and caller drop (Rules 4 & 5), streaming page and 24 MiB response budgets
//! (Rules 10 & 11), and history recording.

use std::time::{Duration, SystemTime};

use fugue_platform::errcode::Error;
use fugue_sqlclassify::{split, Dialect, Kind, Statement};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::history::Run;
use crate::model::Connection;
use crate::pg::query::{PgRowReader, StatementError};
use crate::pg::PgSessionState;
use crate::session::actor::SessionActor;
use crate::session::control::{drive_io, CancelTarget, RunControl};
use crate::session::{
    warning_required, DbValue, QueryResult, RunOutput, DEFAULT_PAGE_ROWS, MAX_PAGE_BYTES, MAX_PAGE_ROWS, MAX_RUN_RESPONSE_BYTES,
};

const WARNING_ORDER: [&str; 5] = ["write", "ddl", "unknown", "no_where", "untrusted"];
/// Fixed reserve for protobuf framing and per-statement metadata under the 24 MiB cap (Rule 11).
const RESPONSE_FIXED_RESERVE: usize = 64 * 1024;
const STATEMENT_META_RESERVE: usize = 256;

pub(super) struct ActiveRun {
    pub(super) conn: Connection,
    pub(super) page_rows: usize,
    pub(super) acknowledged_warning: bool,
    pub(super) sql: String,
    pub(super) caller_cancel: CancellationToken,
    pub(super) reply: oneshot::Sender<Result<RunOutput, Error>>,
}

fn clamp_page_rows(page_rows: usize) -> usize {
    if page_rows == 0 {
        DEFAULT_PAGE_ROWS
    } else {
        page_rows.min(MAX_PAGE_ROWS)
    }
}

fn warning_reasons(stmts: &[Statement<'_>], untrusted: bool) -> Vec<String> {
    let mut flags = [false; 5];
    for st in stmts {
        if !st.mutating() {
            continue;
        }
        match st.kind {
            Kind::Write => flags[0] = true,
            Kind::Ddl => flags[1] = true,
            Kind::Unknown => flags[2] = true,
            Kind::Read => {}
        }
        if st.no_where {
            flags[3] = true;
        }
    }
    flags[4] = untrusted;
    WARNING_ORDER.iter().zip(flags).filter(|&(_, on)| on).map(|(name, _)| (*name).to_owned()).collect()
}

fn new_result(index: u32, st: &Statement<'_>) -> QueryResult {
    QueryResult {
        index,
        kind: st.kind,
        start_offset: u32::try_from(st.start).unwrap_or(u32::MAX),
        end_offset: u32::try_from(st.end).unwrap_or(u32::MAX),
        warnings: if st.no_where { vec!["no_where".to_owned()] } else { Vec::new() },
        columns: Vec::new(),
        rows: Vec::new(),
        has_more: false,
        cut: false,
        rows_affected: 0,
        has_rows_affected: false,
        duration_ms: 0,
        notices: Vec::new(),
        error: None,
    }
}

fn check_initial_warning(conn: &Connection, acknowledged: bool, stmts: &mut [Statement<'_>], state: &PgSessionState) -> Result<(), Error> {
    let untrusted = !state.is_trusted();
    if untrusted {
        for st in stmts.iter_mut() {
            st.distrust();
        }
    }
    let needs_ack = conn.prod_like() && conn.settings.warn_before_prod_writes && !acknowledged;
    if needs_ack && stmts.iter().any(Statement::mutating) {
        return Err(warning_required(warning_reasons(stmts, untrusted)));
    }
    Ok(())
}

pub(super) async fn run_statements(actor: &mut SessionActor, active: ActiveRun) {
    let mut stmts = split(&active.sql, Dialect::Postgres);
    let query_id = match actor.db.new_id("create a query id") {
        Ok(id) => id,
        Err(err) => {
            let _ = active.reply.send(Err(err));
            return;
        }
    };
    if let Err(err) = check_initial_warning(&active.conn, active.acknowledged_warning, &mut stmts, &actor.state) {
        let _ = active.reply.send(Err(err));
        return;
    }

    let password = actor.lease.handle().password().unwrap_or_default();
    let needs_ack = active.conn.prod_like() && active.conn.settings.warn_before_prod_writes && !active.acknowledged_warning;
    let page_rows = clamp_page_rows(active.page_rows);
    let max_run_bytes = MAX_RUN_RESPONSE_BYTES.saturating_sub(RESPONSE_FIXED_RESERVE);
    let mut run_bytes = 0usize;
    let mut results = Vec::with_capacity(stmts.len().min(16));
    let mut ctrl = RunControl::new(&active.caller_cancel);

    for (idx, st) in stmts.iter_mut().enumerate() {
        ctrl.poll_between_statements(actor);
        let index = u32::try_from(idx).unwrap_or(u32::MAX);
        if ctrl.canceled {
            let mut res = new_result(index, st);
            res.error = Some(StatementError::canceled());
            results.push(res);
            break;
        }
        // Rule 7: re-check trust before every statement in the run.
        if !actor.state.is_trusted() {
            let was = st.mutating();
            st.distrust();
            if needs_ack && !was && st.mutating() {
                let mut res = new_result(index, st);
                res.error = Some(StatementError::warning_required());
                results.push(res);
                break;
            }
        }
        let started_at = actor.db.parts.clock.now();
        let (res, stop) =
            exec_one(actor, &mut ctrl, &active.conn, st, index, &password, page_rows, &mut run_bytes, max_run_bytes, started_at).await;
        results.push(res);
        if stop {
            break;
        }
        #[cfg(test)]
        if let Some(hook) = actor.db.sessions.take_between_stmt_hook() {
            hook();
            tokio::task::yield_now().await;
        }
    }

    // Rule 5: wait for the cancel connection to close before accepting the next statement.
    ctrl.await_pending_cancel().await;
    let _ = active.reply.send(Ok(RunOutput { query_id, results }));
}

#[allow(clippy::too_many_arguments)]
async fn exec_one(
    actor: &mut SessionActor,
    ctrl: &mut RunControl<'_>,
    conn: &Connection,
    st: &Statement<'_>,
    index: u32,
    password: &[u8],
    page_rows: usize,
    run_bytes: &mut usize,
    max_run_bytes: usize,
    started_at: SystemTime,
) -> (QueryResult, bool) {
    let mut res = new_result(index, st);
    if st.text.as_bytes().contains(&0) {
        res.error = Some(StatementError::query_failed("statement contains a NUL byte"));
        finish_record(actor, conn, st, &mut res, started_at).await;
        return (res, true);
    }

    let mut reader = match start_and_read(actor, ctrl, st.text, password, page_rows, &mut res, run_bytes, max_run_bytes).await {
        Ok(r) => r,
        Err((err, dead)) => {
            res.error = Some(err);
            if dead {
                actor.closing = true;
                actor.socket_dead = true;
            }
            finish_record(actor, conn, st, &mut res, started_at).await;
            return (res, true);
        }
    };

    res.rows_affected = reader.rows_affected;
    res.has_rows_affected = reader.has_rows_affected;
    res.notices = std::mem::take(&mut reader.notices);
    let notice_bytes: usize = res.notices.iter().map(String::len).sum();
    *run_bytes = run_bytes.saturating_add(notice_bytes);
    if res.error.is_none() {
        res.error = reader.error.take();
    }
    let failed = res.error.is_some();
    finish_record(actor, conn, st, &mut res, started_at).await;
    (res, failed || ctrl.canceled || actor.closing)
}

#[allow(clippy::too_many_arguments)]
async fn start_and_read(
    actor: &mut SessionActor,
    ctrl: &mut RunControl<'_>,
    sql: &str,
    password: &[u8],
    page_rows: usize,
    res: &mut QueryResult,
    run_bytes: &mut usize,
    max_run_bytes: usize,
) -> Result<PgRowReader, (StatementError, bool)> {
    let target = CancelTarget::from_actor(actor);
    let mut reader = match drive_io(
        &target,
        &mut actor.cmd_rx,
        &actor.lease,
        &mut actor.close_acks,
        &mut actor.closing,
        ctrl,
        PgRowReader::start(&mut actor.stream, &mut actor.state, sql, password),
    )
    .await
    {
        Some(Ok(r)) => r,
        Some(Err(_)) => return Err((StatementError::unreachable(), true)),
        None => return Err((StatementError::canceled(), true)),
    };

    res.columns = reader.columns.clone();
    let col_bytes: usize = res.columns.iter().map(|c| c.name.len() + c.type_name.len() + 16).sum();
    *run_bytes = run_bytes.saturating_add(col_bytes + STATEMENT_META_RESERVE);

    if !reader.done {
        let mut page_bytes = 0usize;
        while res.rows.len() < page_rows && page_bytes < MAX_PAGE_BYTES {
            let fut = reader.next_row(&mut actor.stream, &mut actor.state, password);
            match drive_io(&target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, fut).await {
                Some(Ok(Some(row))) => {
                    let row_est: usize = row.iter().map(DbValue::est_bytes).sum::<usize>() + 16;
                    if *run_bytes + row_est > max_run_bytes {
                        res.cut = true;
                        break;
                    }
                    page_bytes += row_est;
                    *run_bytes += row_est;
                    res.rows.push(row);
                }
                Some(Ok(None)) => break,
                Some(Err(_)) => return Err((StatementError::unreachable(), true)),
                None => return Err((StatementError::canceled(), true)),
            }
        }
        if !reader.done && !res.cut {
            let fut = reader.next_row(&mut actor.stream, &mut actor.state, password);
            match drive_io(&target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, fut).await {
                Some(Ok(Some(_))) => res.cut = true,
                Some(Ok(None)) => {}
                Some(Err(_)) => return Err((StatementError::unreachable(), true)),
                None => return Err((StatementError::canceled(), true)),
            }
        }
        if !reader.done {
            // TODO(FUG-672): part 3b keeps the reader open as a cursor on the last statement instead of draining.
            let fut = reader.drain_to_ready(&mut actor.stream, &mut actor.state, password);
            match drive_io(&target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, fut).await {
                Some(Ok(())) => {}
                Some(Err(_)) => return Err((StatementError::unreachable(), true)),
                None => return Err((StatementError::canceled(), true)),
            }
        }
    }
    Ok(reader)
}

async fn finish_record(actor: &SessionActor, conn: &Connection, st: &Statement<'_>, res: &mut QueryResult, started_at: SystemTime) {
    let duration = actor.db.parts.clock.now().duration_since(started_at).unwrap_or(Duration::ZERO);
    res.duration_ms = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
    let rows = if res.has_rows_affected { res.rows_affected } else { i64::try_from(res.rows.len()).unwrap_or(i64::MAX) };
    let error_code = res.error.as_ref().map(|e| e.error_code.as_str()).unwrap_or("");
    let entry = Run { sql: st.text, started_at, duration, rows, error_code, by_agent: false };
    actor.db.record(conn, entry).await;
}
