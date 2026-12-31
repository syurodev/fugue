//! `FetchPage` entry point and `Commit` / `Rollback` execution inside the owning `SessionActor`.

use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio_util::sync::CancellationToken;

use crate::pg::query::PgRowReader;
use crate::session::actor::SessionActor;
use crate::session::control::{drive_io, CancelPolicy, CancelTarget, DriveOutcome, RunControl};
use crate::session::cursor::{
    clamp_page_rows, close_cursor, read_cursor_page, CursorPageOutcome, RESPONSE_FIXED_RESERVE, STATEMENT_META_RESERVE,
};
use crate::session::types::{cursor_expired, QueryResult, TxState, MAX_RUN_RESPONSE_BYTES};

/// Runs `FetchPage` against the session's active cursor (no history entry, Rule 5).
pub(super) async fn fetch_page_from_cursor(
    actor: &mut SessionActor,
    query_id: &str,
    page_rows: usize,
    caller_cancel: CancellationToken,
) -> Result<QueryResult, Error> {
    if actor.cursor.as_ref().is_none_or(|c| c.query_id != query_id) {
        return Err(cursor_expired());
    }
    let Some(mut cur) = actor.cursor.take() else { return Err(cursor_expired()) };
    let started_at = actor.clock.now();
    let mut res = cur.base_result();
    let password = actor.lease.handle().password().unwrap_or_default();
    let in_tx = actor.state.tx_status != b'I';
    let mut ctrl = RunControl::new(&caller_cancel);
    let max_run_bytes = MAX_RUN_RESPONSE_BYTES.saturating_sub(RESPONSE_FIXED_RESERVE);
    let mut run_bytes = cur.reader.columns.iter().map(|c| c.name.len() + c.type_name.len() + 16).sum::<usize>() + STATEMENT_META_RESERVE;
    let mut over_budget = false;

    let outcome = read_cursor_page(
        actor,
        &mut cur,
        &mut ctrl,
        &caller_cancel,
        &password,
        clamp_page_rows(page_rows),
        &mut res,
        &mut run_bytes,
        max_run_bytes,
        &mut over_budget,
        in_tx,
    )
    .await;

    if !ctrl.await_pending_cancel().await {
        actor.closing = true;
    }
    res.duration_ms = i64::try_from(actor.clock.now().duration_since(started_at).unwrap_or(Duration::ZERO).as_millis()).unwrap_or(i64::MAX);
    match outcome {
        Ok(CursorPageOutcome::Ready { keep_cursor }) => {
            if keep_cursor && !actor.closing {
                cur.last_used = actor.clock.now();
                actor.cursor = Some(cur);
            }
            Ok(res)
        }
        Ok(CursorPageOutcome::PausedInTx) => {
            if !actor.closing {
                actor.cursor = Some(cur);
            }
            Ok(res)
        }
        Err((err, dead)) => {
            if dead {
                actor.closing = true;
                actor.socket_dead = true;
            }
            res.error = Some(err);
            res.has_more = false;
            Ok(res)
        }
    }
}

/// Closes any open cursor and runs `COMMIT` or `ROLLBACK` without caller-drop cancellation (Rule 9).
pub(super) async fn run_tx_verb(actor: &mut SessionActor, verb: &str) -> Result<TxState, Error> {
    let password = actor.lease.handle().password().unwrap_or_default();
    close_cursor(actor, &password).await;
    if actor.socket_dead {
        return Err(Error::new(Code::DatabaseUnreachable, "the database connection was lost"));
    }
    let never_cancel = CancellationToken::new();
    let mut ctrl = RunControl::new(&never_cancel);
    let target = CancelTarget::from_actor(actor);
    let start_fut = PgRowReader::start(&mut actor.stream, &mut actor.state, verb, &password);
    let mut reader = match drive_io(
        &target,
        &mut actor.cmd_rx,
        &actor.lease,
        &mut actor.close_acks,
        &mut actor.closing,
        &mut ctrl,
        start_fut,
        false,
        CancelPolicy::IgnoreCallerCancel,
    )
    .await
    {
        DriveOutcome::Done(Ok(r)) => r,
        DriveOutcome::Done(Err(_)) | DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => {
            actor.closing = true;
            actor.socket_dead = true;
            return Err(Error::new(Code::DatabaseUnreachable, "the database connection was lost"));
        }
    };
    if !reader.done {
        let drain_fut = reader.drain_to_ready(&mut actor.stream, &mut actor.state, &password);
        match drive_io(
            &target,
            &mut actor.cmd_rx,
            &actor.lease,
            &mut actor.close_acks,
            &mut actor.closing,
            &mut ctrl,
            drain_fut,
            false,
            CancelPolicy::IgnoreCallerCancel,
        )
        .await
        {
            DriveOutcome::Done(Ok(())) => {}
            DriveOutcome::Done(Err(_)) | DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => {
                actor.closing = true;
                actor.socket_dead = true;
                return Err(Error::new(Code::DatabaseUnreachable, "the database connection was lost"));
            }
        }
    }
    actor.tx_state.update_status(actor.state.tx_status);
    if !ctrl.await_pending_cancel().await {
        actor.closing = true;
    }
    if reader.error.is_some() {
        // Never include server text in RPC errors (Rule 9).
        return Err(Error::new(Code::DatabaseQueryFailed, "the transaction statement failed"));
    }
    Ok(actor.tx_state.snapshot())
}
