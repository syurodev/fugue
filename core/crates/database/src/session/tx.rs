//! Cursor close (bounded & interruptible), `FetchPage` entry point, and `Commit` / `Rollback`
//! execution inside the owning `SessionActor` (Rules 4–9, PR #780 items 1 & 3).

use std::collections::VecDeque;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio_util::sync::CancellationToken;

use crate::pg::query::PgRowReader;
use crate::session::actor::SessionActor;
use crate::session::control::{drive_io, CancelPolicy, CancelTarget, DriveOutcome, RunControl};
use crate::session::cursor::{read_cursor_page, CursorPageOutcome, RESPONSE_FIXED_RESERVE, STATEMENT_META_RESERVE};
use crate::session::cursor_batch::clamp_page_rows;
use crate::session::types::{cursor_expired, QueryResult, TxState, CURSOR_CLOSE_TIMEOUT, MAX_RUN_RESPONSE_BYTES};
use crate::session::SessionCmd;

/// Outcome of closing an open portal cursor outside `read_cursor_page`.
pub(super) enum CloseCursorOutcome {
    Ok,
    ServerError,
    Dead,
}

fn busy_err() -> Error {
    Error::new(Code::DatabaseSessionBusy, "the session is running a statement")
}

/// What a cursor close runs ahead of, which decides how commands arriving during it are answered.
pub(super) enum CloseFor<'a> {
    /// Idle expiry: the user started nothing, so commands are held for the actor loop.
    IdleExpiry,
    /// An admitted `RunQuery`: a `CancelQuery` sets the flag so that run does not start.
    Run(&'a mut bool),
    /// An admitted `Commit` or `Rollback`.
    TxEnd,
}

/// Cancels every held `RunQuery` before it starts; `false` when none is held.
fn cancel_held_runs(held: &VecDeque<SessionCmd>) -> bool {
    let mut any = false;
    for cmd in held {
        match cmd {
            SessionCmd::RunQuery { caller_cancel, .. } | SessionCmd::ExportResult { caller_cancel, .. } => {
                // The run polls this token before its first statement, so nothing is sent.
                caller_cancel.cancel();
                any = true;
            }
            _ => {}
        }
    }
    any
}

/// Closes any open portal using `Close('P', "") + Sync` (never `CancelRequest`), reacting to
/// `Close`, lease cancellation, and `CURSOR_CLOSE_TIMEOUT` (PR #780 item 3).
///
/// The close itself is never cancelled.
pub(super) async fn close_cursor(actor: &mut SessionActor, password: &[u8], mut close_for: CloseFor<'_>) -> CloseCursorOutcome {
    let Some(mut cur) = actor.cursor.take() else { return CloseCursorOutcome::Ok };
    cur.held.clear();
    if actor.socket_dead || cur.reader.done {
        return CloseCursorOutcome::Ok;
    }
    let deadline = tokio::time::sleep(CURSOR_CLOSE_TIMEOUT);
    tokio::pin!(deadline);
    let close_res = {
        let close_fut = cur.reader.close_portal(&mut actor.stream, &mut actor.state, password);
        tokio::pin!(close_fut);
        loop {
            tokio::select! {
                res = &mut close_fut => break Some(res),
                cmd = actor.cmd_rx.recv() => match cmd {
                    Some(SessionCmd::Close { ack }) => {
                        if let Some(ack) = ack {
                            actor.close_acks.push(ack);
                        }
                        break None;
                    }
                    // Closing a cursor is not cancellable: dropping the socket here would lose an
                    // open transaction. The other arms still bound the wait.
                    Some(SessionCmd::CancelQuery { reply }) => {
                        let canceled = match &mut close_for {
                            CloseFor::IdleExpiry => cancel_held_runs(&actor.held),
                            CloseFor::Run(canceled) => {
                                **canceled = true;
                                true
                            }
                            CloseFor::TxEnd => false,
                        };
                        let _ = reply.send(Ok(canceled));
                    }
                    Some(SessionCmd::Orphan) => match &mut close_for {
                        CloseFor::IdleExpiry => {
                            cancel_held_runs(&actor.held);
                        }
                        CloseFor::Run(canceled) => {
                            **canceled = true;
                        }
                        CloseFor::TxEnd => {}
                    },
                    Some(cmd) if matches!(close_for, CloseFor::IdleExpiry) => {
                        actor.held.push_back(cmd);
                        #[cfg(test)]
                        actor.sessions.cmd_held.notify_one();
                    }
                    Some(SessionCmd::RunQuery { reply, .. }) => {
                        let _ = reply.send(Err(busy_err()));
                    }
                    Some(SessionCmd::FetchPage { reply, .. }) => {
                        let _ = reply.send(Err(busy_err()));
                    }
                    Some(SessionCmd::ExportResult { reply, .. }) => {
                        let _ = reply.send(Err(busy_err()));
                    }
                    Some(SessionCmd::Commit { reply } | SessionCmd::Rollback { reply }) => {
                        let _ = reply.send(Err(busy_err()));
                    }
                    None => break None,
                },
                () = actor.lease.cancelled() => break None,
                () = &mut deadline => break None,
            }
        }
    };
    match close_res {
        Some(Ok(())) => {
            actor.tx_state.update_status(actor.state.tx_status);
            if cur.reader.error.is_some() {
                CloseCursorOutcome::ServerError
            } else {
                CloseCursorOutcome::Ok
            }
        }
        Some(Err(_)) | None => {
            actor.closing = true;
            actor.socket_dead = true;
            CloseCursorOutcome::Dead
        }
    }
}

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
    let mut run_bytes = cur.reader.columns.iter().map(crate::pg::value::ResultColumn::est_bytes).sum::<usize>() + STATEMENT_META_RESERVE;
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
                cur.last_used = actor.clock.now();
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
    match close_cursor(actor, &password, CloseFor::TxEnd).await {
        CloseCursorOutcome::Ok => {}
        CloseCursorOutcome::ServerError => {
            // Never include server text in RPC errors (Rule 9, PR #780 item 1).
            return Err(Error::new(Code::DatabaseQueryFailed, "the transaction statement failed"));
        }
        CloseCursorOutcome::Dead => {
            return Err(Error::new(Code::DatabaseUnreachable, "the database connection was lost"));
        }
    }
    if actor.socket_dead {
        return Err(Error::new(Code::DatabaseUnreachable, "the database connection was lost"));
    }
    let never_cancel = CancellationToken::new();
    let mut ctrl = RunControl::new(&never_cancel);
    let target = CancelTarget::from_actor(actor);
    let start_fut = PgRowReader::start(&mut actor.stream, &mut actor.state, verb, &[], &password);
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
    // The actor clears the running bit only after this returns; the reply describes the end state.
    Ok(TxState { running: false, ..actor.tx_state.snapshot() })
}
