//! Execution of one `RunQuery` run inside the owning `SessionActor` task.
//!
//! Enforces prod warning checks (initial + per-statement, Rule 7), cancel propagation across
//! statements and caller drop (Rules 4 & 5), streaming page and 24 MiB response budgets
//! (Rules 10 & 11), and history recording.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::Error;
use fugue_sqlclassify::{split, Dialect, Kind, Statement};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::history::Run;
use crate::model::Connection;
use crate::pg::query::{NextRow, PgRowReader, StatementError};
use crate::pg::PgSessionState;
use crate::service::Database;
use crate::session::actor::SessionActor;
use crate::session::control::{drive_io, CancelTarget, DriveOutcome, RunControl};
use crate::session::{
    warning_required, DbValue, QueryResult, RunOutput, DEFAULT_PAGE_ROWS, MAX_PAGE_BYTES, MAX_PAGE_ROWS, MAX_RUN_RESPONSE_BYTES,
};

const WARNING_ORDER: [&str; 5] = ["write", "ddl", "unknown", "no_where", "untrusted"];
/// Fixed reserve for protobuf framing and per-statement metadata under the 24 MiB cap (Rule 11).
const RESPONSE_FIXED_RESERVE: usize = 256 * 1024;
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

pub(super) async fn run_statements(actor: &mut SessionActor, db: &Arc<Database>, active: ActiveRun) {
    let mut stmts = split(&active.sql, Dialect::Postgres);
    let query_id = match db.new_id("create a query id") {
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
    let mut over_budget = false;
    let mut results = Vec::with_capacity(stmts.len().min(16));
    let mut ctrl = RunControl::new(&active.caller_cancel);

    for idx in 0..stmts.len() {
        ctrl.poll_between_statements(actor);
        let index = u32::try_from(idx).unwrap_or(u32::MAX);
        if ctrl.canceled {
            let mut res = new_result(index, &stmts[idx]);
            res.error = Some(StatementError::canceled());
            results.push(res);
            break;
        }
        // Rule 7: re-check trust before every statement in the run.
        if !actor.state.is_trusted() {
            let was = stmts[idx].mutating();
            stmts[idx].distrust();
            if needs_ack && !was && stmts[idx].mutating() {
                let mut res = new_result(index, &stmts[idx]);
                res.error = Some(StatementError::warning_required());
                results.push(res);
                break;
            }
        }
        let started_at = actor.clock.now();
        let (res, stop) = exec_one(
            actor,
            db,
            &mut ctrl,
            &active.conn,
            &stmts[idx],
            index,
            &password,
            page_rows,
            &mut run_bytes,
            max_run_bytes,
            &mut over_budget,
            started_at,
        )
        .await;
        let succeeded = res.error.is_none();
        results.push(res);
        if stop {
            // Finding 2: mark the next unstarted statement canceled so a canceled script never
            // looks complete when the cancel landed during a succeeding statement.
            if succeeded && (ctrl.canceled || actor.closing) {
                if let Some(next_st) = stmts.get(idx + 1) {
                    let mut next_res = new_result(u32::try_from(idx + 1).unwrap_or(u32::MAX), next_st);
                    next_res.error = Some(StatementError::canceled());
                    results.push(next_res);
                }
            }
            break;
        }
        #[cfg(test)]
        if let Some(hook) = actor.sessions.take_between_stmt_hook() {
            hook();
            tokio::task::yield_now().await;
        }
    }

    // Rule 5: wait for the cancel connection to close before accepting the next statement.
    // If EOF was not observed (timeout/error), close the session so a late cancel cannot hit the
    // next statement on the same backend.
    if !ctrl.await_pending_cancel().await {
        actor.closing = true;
    }
    let _ = active.reply.send(Ok(RunOutput { query_id, results }));
}

#[allow(clippy::too_many_arguments)]
async fn exec_one(
    actor: &mut SessionActor,
    db: &Arc<Database>,
    ctrl: &mut RunControl<'_>,
    conn: &Connection,
    st: &Statement<'_>,
    index: u32,
    password: &[u8],
    page_rows: usize,
    run_bytes: &mut usize,
    max_run_bytes: usize,
    over_budget: &mut bool,
    started_at: SystemTime,
) -> (QueryResult, bool) {
    let mut res = new_result(index, st);
    if st.text.as_bytes().contains(&0) {
        res.error = Some(StatementError::query_failed("statement contains a NUL byte"));
        finish_record(actor, db, conn, st, &mut res, started_at).await;
        return (res, true);
    }

    let mut reader = match start_and_read(actor, ctrl, st.text, password, page_rows, &mut res, run_bytes, max_run_bytes, over_budget).await
    {
        Ok(r) => r,
        Err((err, dead)) => {
            res.error = Some(err);
            if dead {
                actor.closing = true;
                actor.socket_dead = true;
            }
            finish_record(actor, db, conn, st, &mut res, started_at).await;
            return (res, true);
        }
    };

    res.rows_affected = reader.rows_affected;
    res.has_rows_affected = reader.has_rows_affected;
    let notices = std::mem::take(&mut reader.notices);
    let notice_bytes: usize = notices.iter().map(|n| n.len() + 8).sum();
    if !notices.is_empty() && !*over_budget && run_bytes.saturating_add(notice_bytes) <= max_run_bytes {
        *run_bytes = run_bytes.saturating_add(notice_bytes);
        res.notices = notices;
    } else if !notices.is_empty() {
        *over_budget = true;
        res.cut = true;
    }
    if res.error.is_none() {
        res.error = reader.error.take();
    }
    let failed = res.error.is_some();
    finish_record(actor, db, conn, st, &mut res, started_at).await;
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
    over_budget: &mut bool,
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
        true,
    )
    .await
    {
        DriveOutcome::Done(Ok(r)) => r,
        DriveOutcome::Done(Err((saved_err, _))) => return Err((saved_err.unwrap_or_else(StatementError::unreachable), true)),
        DriveOutcome::CanceledBeforeStart => return Err((StatementError::canceled(), false)),
        DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
    };

    let col_bytes: usize = reader.columns.iter().map(|c| c.name.len() + c.type_name.len() + 16).sum();
    let keep_cols = !*over_budget && run_bytes.saturating_add(col_bytes.saturating_add(STATEMENT_META_RESERVE)) <= max_run_bytes;
    if keep_cols {
        *run_bytes = run_bytes.saturating_add(col_bytes.saturating_add(STATEMENT_META_RESERVE));
        res.columns = reader.columns.clone();
    } else {
        *over_budget = true;
        *run_bytes = run_bytes.saturating_add(STATEMENT_META_RESERVE);
        res.cut = true;
    }

    if !reader.done && keep_cols {
        let mut page_bytes = 0usize;
        while res.rows.len() < page_rows && page_bytes < MAX_PAGE_BYTES {
            let page_rem = MAX_PAGE_BYTES.saturating_sub(page_bytes);
            let run_rem = max_run_bytes.saturating_sub(*run_bytes);
            let row_budget = if res.rows.is_empty() { run_rem } else { page_rem.min(run_rem) };
            let fut = reader.next_row(&mut actor.stream, &mut actor.state, password, Some(row_budget));
            match drive_io(&target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, fut, false).await {
                DriveOutcome::Done(Ok(NextRow::Row(row))) => {
                    let row_est: usize = row.iter().map(DbValue::est_bytes).sum::<usize>() + 16;
                    page_bytes = page_bytes.saturating_add(row_est);
                    *run_bytes = run_bytes.saturating_add(row_est);
                    res.rows.push(row);
                }
                DriveOutcome::Done(Ok(NextRow::Oversized)) => {
                    if res.rows.is_empty() || run_rem <= page_rem {
                        *over_budget = true;
                    }
                    res.cut = true;
                    break;
                }
                DriveOutcome::Done(Ok(NextRow::End)) => break,
                DriveOutcome::Done(Err(_)) => return Err((reader.error.take().unwrap_or_else(StatementError::unreachable), true)),
                DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
            }
        }
        if !reader.done && !res.cut {
            let fut = reader.next_row(&mut actor.stream, &mut actor.state, password, None);
            match drive_io(&target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, fut, false).await {
                DriveOutcome::Done(Ok(NextRow::Row(_) | NextRow::Oversized)) => res.cut = true,
                DriveOutcome::Done(Ok(NextRow::End)) => {}
                DriveOutcome::Done(Err(_)) => return Err((reader.error.take().unwrap_or_else(StatementError::unreachable), true)),
                DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
            }
        }
    }
    if !reader.done {
        // TODO(FUG-672): part 3b keeps the reader open as a cursor on the last statement instead of draining.
        let fut = reader.drain_to_ready(&mut actor.stream, &mut actor.state, password);
        match drive_io(&target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, fut, false).await {
            DriveOutcome::Done(Ok(())) => {}
            DriveOutcome::Done(Err(_)) => return Err((reader.error.take().unwrap_or_else(StatementError::unreachable), true)),
            DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
        }
    }
    Ok(reader)
}

async fn finish_record(
    actor: &SessionActor,
    db: &Arc<Database>,
    conn: &Connection,
    st: &Statement<'_>,
    res: &mut QueryResult,
    started_at: SystemTime,
) {
    let duration = actor.clock.now().duration_since(started_at).unwrap_or(Duration::ZERO);
    res.duration_ms = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
    let rows = if res.has_rows_affected { res.rows_affected } else { i64::try_from(res.rows.len()).unwrap_or(i64::MAX) };
    let error_code = res.error.as_ref().map(|e| e.error_code.as_str()).unwrap_or("");
    let entry = Run { sql: st.text, started_at, duration, rows, error_code, by_agent: false };
    db.record(conn, entry).await;
}
