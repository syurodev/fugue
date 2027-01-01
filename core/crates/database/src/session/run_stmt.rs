//! Single-statement execution helpers for `session/run.rs` (portal and non-portal paths).

use std::collections::VecDeque;
use std::sync::PoisonError;

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::Statement;
use tokio_util::sync::CancellationToken;

use crate::catalog::sources::resolve_column_sources;
use crate::pg::query::{NextRow, PgRowReader, StatementError};
use crate::session::actor::SessionActor;
use crate::session::control::{drive_io, CancelPolicy, CancelTarget, DriveOutcome, RunControl};
use crate::session::cursor::{read_cursor_page, CursorPageOutcome, OpenCursor, STATEMENT_META_RESERVE};
use crate::session::cursor_batch::stage_row_cells;
use crate::session::{QueryResult, SessionCmd, MAX_PAGE_BYTES};

fn busy_err() -> Error {
    Error::new(Code::DatabaseSessionBusy, "the session is running a statement")
}

async fn resolve_sources_live(actor: &mut SessionActor, ctrl: &mut RunControl<'_>, reader: &mut PgRowReader) -> bool {
    let has_sources = reader.field_sources.iter().any(|&(oid, attr)| oid != 0 && attr > 0);
    if !has_sources {
        return true;
    }
    if ctrl.canceled || actor.closing {
        return false;
    }
    let lease = &actor.lease;
    let mut pinned = std::pin::pin!(resolve_column_sources(lease, &mut reader.columns, &reader.field_sources));
    loop {
        tokio::select! {
            () = &mut pinned => return true,
            cmd = actor.cmd_rx.recv() => match cmd {
                Some(SessionCmd::RunQuery { reply, .. }) => { let _ = reply.send(Err(busy_err())); }
                Some(SessionCmd::FetchPage { reply, .. }) => { let _ = reply.send(Err(busy_err())); }
                Some(SessionCmd::Commit { reply } | SessionCmd::Rollback { reply }) => { let _ = reply.send(Err(busy_err())); }
                Some(SessionCmd::CancelQuery { reply }) => {
                    let _ = reply.send(Ok(true));
                    ctrl.canceled = true;
                    return false;
                }
                Some(SessionCmd::Close { ack }) => {
                    if let Some(ack) = ack { actor.close_acks.push(ack); }
                    actor.closing = true;
                    ctrl.canceled = true;
                    return false;
                }
                None => {
                    actor.closing = true;
                    ctrl.canceled = true;
                    return false;
                }
            },
            () = ctrl.caller_cancel.cancelled(), if !ctrl.canceled => { ctrl.canceled = true; return false; }
            () = lease.cancelled(), if !actor.closing => {
                actor.closing = true;
                ctrl.canceled = true;
                return false;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn exec_portal(
    actor: &mut SessionActor,
    ctrl: &mut RunControl<'_>,
    caller_cancel: &CancellationToken,
    query_id: &str,
    st: &Statement<'_>,
    index: u32,
    password: &[u8],
    page_rows: usize,
    res: &mut QueryResult,
    run_bytes: &mut usize,
    max_run_bytes: usize,
    over_budget: &mut bool,
) -> bool {
    let target = CancelTarget::from_actor(actor);
    let mut reader = match drive_io(
        &target,
        &mut actor.cmd_rx,
        &actor.lease,
        &mut actor.close_acks,
        &mut actor.closing,
        ctrl,
        PgRowReader::start_portal(&mut actor.stream, &mut actor.state, st.text, password),
        true,
        CancelPolicy::WireCancel,
    )
    .await
    {
        DriveOutcome::Done(Ok(r)) => r,
        DriveOutcome::Done(Err((saved_err, _))) => {
            res.error = Some(saved_err.unwrap_or_else(StatementError::unreachable));
            actor.closing = true;
            actor.socket_dead = true;
            return true;
        }
        DriveOutcome::CanceledBeforeStart => {
            res.error = Some(StatementError::canceled());
            return true;
        }
        DriveOutcome::TimedOut => {
            res.error = Some(StatementError::canceled());
            actor.closing = true;
            actor.socket_dead = true;
            return true;
        }
    };

    if !resolve_sources_live(actor, ctrl, &mut reader).await {
        res.error = Some(StatementError::canceled());
        if actor.closing {
            actor.socket_dead = true;
            return true;
        }
        if !reader.done {
            let close_fut = reader.close_portal(&mut actor.stream, &mut actor.state, password);
            if matches!(
                drive_io(
                    &target,
                    &mut actor.cmd_rx,
                    &actor.lease,
                    &mut actor.close_acks,
                    &mut actor.closing,
                    ctrl,
                    close_fut,
                    false,
                    CancelPolicy::WireCancel
                )
                .await,
                DriveOutcome::Done(Err(_)) | DriveOutcome::TimedOut | DriveOutcome::CanceledBeforeStart
            ) {
                actor.closing = true;
                actor.socket_dead = true;
            }
        }
        return true;
    }
    let col_bytes: usize = reader.columns.iter().map(crate::pg::value::ResultColumn::est_bytes).sum();
    let keep_cols = !*over_budget && run_bytes.saturating_add(col_bytes.saturating_add(STATEMENT_META_RESERVE)) <= max_run_bytes;
    if keep_cols {
        *run_bytes = run_bytes.saturating_add(col_bytes.saturating_add(STATEMENT_META_RESERVE));
        res.columns = reader.columns.clone();
    } else {
        *over_budget = true;
        *run_bytes = run_bytes.saturating_add(STATEMENT_META_RESERVE);
        res.cut = true;
    }

    // If start_portal fell back to NoData and completed immediately, finish without creating a cursor.
    // When !keep_cols (Item 8), still execute and drain the described portal so the statement runs.
    if reader.done || !keep_cols {
        let mut r = reader;
        if !r.done {
            let drain_fut = r.execute_and_drain_portal(&mut actor.stream, &mut actor.state, password);
            if matches!(
                drive_io(
                    &target,
                    &mut actor.cmd_rx,
                    &actor.lease,
                    &mut actor.close_acks,
                    &mut actor.closing,
                    ctrl,
                    drain_fut,
                    false,
                    CancelPolicy::WireCancel,
                )
                .await,
                DriveOutcome::Done(Err(_)) | DriveOutcome::TimedOut | DriveOutcome::CanceledBeforeStart
            ) {
                actor.closing = true;
                actor.socket_dead = true;
                res.error = Some(r.error.take().unwrap_or_else(StatementError::unreachable));
                return true;
            }
        }
        res.rows_affected = r.rows_affected;
        res.has_rows_affected = r.has_rows_affected;
        res.notices = std::mem::take(&mut r.notices);
        res.error = r.error.take();
        return res.error.is_some() || ctrl.canceled || actor.closing;
    }

    let mut cur = OpenCursor {
        query_id: query_id.to_owned(),
        result_index: index,
        kind: st.kind,
        start_offset: res.start_offset,
        end_offset: res.end_offset,
        warnings: res.warnings.clone(),
        reader,
        held: VecDeque::new(),
        next_row_index: 0,
        last_used: actor.clock.now(),
        seen_rows: 0,
        seen_bytes: 0,
        last_batch: 0,
        dropped_row: false,
    };
    let outcome =
        read_cursor_page(actor, &mut cur, ctrl, caller_cancel, password, page_rows, res, run_bytes, max_run_bytes, over_budget, false)
            .await;
    match outcome {
        Ok(CursorPageOutcome::Ready { keep_cursor }) => {
            if keep_cursor && !actor.closing {
                cur.last_used = actor.clock.now();
                actor.cursor = Some(cur);
            }
            res.error.is_some() || ctrl.canceled || actor.closing
        }
        Ok(CursorPageOutcome::PausedInTx) => true,
        Err((err, dead)) => {
            res.error = Some(err);
            if dead {
                actor.closing = true;
                actor.socket_dead = true;
            }
            true
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn start_and_read(
    actor: &mut SessionActor,
    ctrl: &mut RunControl<'_>,
    query_id: &str,
    index: u32,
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
        CancelPolicy::WireCancel,
    )
    .await
    {
        DriveOutcome::Done(Ok(r)) => r,
        DriveOutcome::Done(Err((saved_err, _))) => return Err((saved_err.unwrap_or_else(StatementError::unreachable), true)),
        DriveOutcome::CanceledBeforeStart => return Err((StatementError::canceled(), false)),
        DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
    };

    if !resolve_sources_live(actor, ctrl, &mut reader).await {
        ctrl.trigger_wire_cancel(&target);
        let mut dead = actor.closing;
        if !dead && !reader.done {
            let fut = reader.drain_to_ready(&mut actor.stream, &mut actor.state, password);
            if matches!(
                drive_io(
                    &target,
                    &mut actor.cmd_rx,
                    &actor.lease,
                    &mut actor.close_acks,
                    &mut actor.closing,
                    ctrl,
                    fut,
                    false,
                    CancelPolicy::WireCancel
                )
                .await,
                DriveOutcome::Done(Err(_)) | DriveOutcome::TimedOut | DriveOutcome::CanceledBeforeStart
            ) {
                dead = true;
            }
        }
        return Err((StatementError::canceled(), dead || actor.closing));
    }
    let col_bytes: usize = reader.columns.iter().map(crate::pg::value::ResultColumn::est_bytes).sum();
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
        let cell_store = Some(&actor.cells);
        while res.rows.len() < page_rows && page_bytes < MAX_PAGE_BYTES {
            let page_rem = MAX_PAGE_BYTES.saturating_sub(page_bytes);
            let run_rem = max_run_bytes.saturating_sub(*run_bytes);
            let row_budget = if res.rows.is_empty() { run_rem } else { page_rem.min(run_rem) };
            let fut = reader.next_row(&mut actor.stream, &mut actor.state, password, Some(row_budget), cell_store);
            match drive_io(
                &target,
                &mut actor.cmd_rx,
                &actor.lease,
                &mut actor.close_acks,
                &mut actor.closing,
                ctrl,
                fut,
                false,
                CancelPolicy::WireCancel,
            )
            .await
            {
                DriveOutcome::Done(Ok(NextRow::Row(mut row))) => {
                    let row_est = row.est_bytes();
                    page_bytes = page_bytes.saturating_add(row_est);
                    *run_bytes = run_bytes.saturating_add(row_est);
                    let row_idx = u64::try_from(res.rows.len()).unwrap_or(u64::MAX);
                    stage_row_cells(actor, query_id, index, row_idx, &mut row);
                    res.rows.push(row.cells);
                }
                DriveOutcome::Done(Ok(NextRow::Oversized)) => {
                    if res.rows.is_empty() || run_rem <= page_rem {
                        *over_budget = true;
                    }
                    res.cut = true;
                    break;
                }
                DriveOutcome::Done(Ok(NextRow::Suspended | NextRow::End)) => break,
                DriveOutcome::Done(Err(_)) => {
                    actor.cells.lock().unwrap_or_else(PoisonError::into_inner).clear_staging();
                    return Err((reader.error.take().unwrap_or_else(StatementError::unreachable), true));
                }
                DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => {
                    actor.cells.lock().unwrap_or_else(PoisonError::into_inner).clear_staging();
                    return Err((StatementError::canceled(), true));
                }
            }
        }
        actor.cells.lock().unwrap_or_else(PoisonError::into_inner).commit_staging_before(
            query_id,
            index,
            u64::try_from(res.rows.len()).unwrap_or(u64::MAX),
        );
        if !reader.done && !res.cut {
            let fut = reader.next_row(&mut actor.stream, &mut actor.state, password, None, None);
            match drive_io(
                &target,
                &mut actor.cmd_rx,
                &actor.lease,
                &mut actor.close_acks,
                &mut actor.closing,
                ctrl,
                fut,
                false,
                CancelPolicy::WireCancel,
            )
            .await
            {
                DriveOutcome::Done(Ok(NextRow::Row(_) | NextRow::Oversized)) => res.cut = true,
                DriveOutcome::Done(Ok(NextRow::Suspended | NextRow::End)) => {}
                DriveOutcome::Done(Err(_)) => return Err((reader.error.take().unwrap_or_else(StatementError::unreachable), true)),
                DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
            }
        }
    }
    if !reader.done {
        let fut = reader.drain_to_ready(&mut actor.stream, &mut actor.state, password);
        match drive_io(
            &target,
            &mut actor.cmd_rx,
            &actor.lease,
            &mut actor.close_acks,
            &mut actor.closing,
            ctrl,
            fut,
            false,
            CancelPolicy::WireCancel,
        )
        .await
        {
            DriveOutcome::Done(Ok(())) => {}
            DriveOutcome::Done(Err(_)) => return Err((reader.error.take().unwrap_or_else(StatementError::unreachable), true)),
            DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
        }
    }
    Ok(reader)
}
