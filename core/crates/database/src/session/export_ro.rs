//! Read-only transaction wrapper helpers for `session::export`.
//!
//! Idle sessions wrap the export in `BEGIN READ ONLY`, `SET LOCAL bytea_output = 'hex'`, and
//! `ROLLBACK`. Inside an active user transaction, the export wraps itself in `SAVEPOINT
//! fugue_export`, `SET TRANSACTION READ ONLY`, `SET LOCAL bytea_output = 'hex'`, then always exits
//! with `ROLLBACK TO SAVEPOINT fugue_export` and `RELEASE SAVEPOINT fugue_export` so the user's
//! transaction and settings stay as they were and remain usable.

use fugue_platform::errcode::{Code, Error};

use crate::pg::query::{PgRowReader, StatementError};
use crate::session::actor::SessionActor;
use crate::session::control::{drive_io, CancelPolicy, CancelTarget, DriveOutcome, RunControl};
use crate::session::{SessionCmd, CANCEL_STOP_WAIT};

const SAVEPOINT_CMD: &str = "SAVEPOINT fugue_export";
const SET_RO_CMD: &str = "SET TRANSACTION READ ONLY";
const SET_BYTEA_HEX_CMD: &str = "SET LOCAL bytea_output = 'hex'";
const ROLLBACK_SP_CMD: &str = "ROLLBACK TO SAVEPOINT fugue_export";
const RELEASE_SP_CMD: &str = "RELEASE SAVEPOINT fugue_export";
const BEGIN_RO_CMD: &str = "BEGIN READ ONLY";
const ROLLBACK_CMD: &str = "ROLLBACK";

pub(super) enum RoWrap {
    Idle,
    Savepoint,
}

pub(super) fn stmt_to_error(err: StatementError) -> Error {
    let msg = if err.message.is_empty() { "the export statement failed".to_owned() } else { err.message };
    Error::new(err.error_code, msg)
}

pub(super) fn err_lost() -> Error {
    Error::new(Code::DatabaseUnreachable, "the database connection was lost")
}

pub(super) fn err_canceled() -> Error {
    Error::new(Code::Canceled, "the export was canceled")
}

fn busy_err() -> Error {
    Error::new(Code::DatabaseSessionBusy, "the session is running a statement")
}

/// Runs a wrapper entry statement (`BEGIN READ ONLY`, `SAVEPOINT`, `SET TRANSACTION READ ONLY`,
/// `SET LOCAL bytea_output = 'hex'`). Does NOT fail merely because `ctrl.canceled` became true
/// while the statement succeeded, so callers always know whether cleanup is needed.
async fn run_enter_stmt(
    actor: &mut SessionActor,
    ctrl: &mut RunControl<'_>,
    target: &CancelTarget,
    sql: &str,
    pw: &[u8],
) -> Result<(), Error> {
    let start_fut = PgRowReader::start(&mut actor.stream, &mut actor.state, sql, &[], pw);
    let mut reader = match drive_io(
        target,
        &mut actor.cmd_rx,
        &actor.lease,
        &mut actor.close_acks,
        &mut actor.closing,
        ctrl,
        start_fut,
        true,
        CancelPolicy::WireCancel,
    )
    .await
    {
        DriveOutcome::Done(Ok(r)) => r,
        DriveOutcome::Done(Err((Some(stmt_err), _))) => {
            actor.closing = true;
            actor.socket_dead = true;
            return Err(stmt_to_error(stmt_err));
        }
        DriveOutcome::Done(Err((None, _))) | DriveOutcome::TimedOut => {
            actor.closing = true;
            actor.socket_dead = true;
            return Err(err_lost());
        }
        DriveOutcome::CanceledBeforeStart => return Err(err_canceled()),
    };
    if !reader.done {
        let drain_fut = reader.drain_to_ready(&mut actor.stream, &mut actor.state, pw);
        match drive_io(
            target,
            &mut actor.cmd_rx,
            &actor.lease,
            &mut actor.close_acks,
            &mut actor.closing,
            ctrl,
            drain_fut,
            false,
            CancelPolicy::WireCancel,
        )
        .await
        {
            DriveOutcome::Done(Ok(())) => {}
            DriveOutcome::Done(Err(_)) | DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => {
                actor.closing = true;
                actor.socket_dead = true;
                return Err(err_lost());
            }
        }
    }
    actor.tx_state.update_status(actor.state.tx_status);
    if let Some(err) = reader.error {
        return Err(stmt_to_error(err));
    }
    Ok(())
}

/// Drives a cleanup future to completion without reacting to `caller_cancel` or `CancelQuery`.
async fn drive_cleanup<F, T>(
    cmd_rx: &mut tokio::sync::mpsc::UnboundedReceiver<SessionCmd>,
    lease: &crate::pool::Lease,
    close_acks: &mut Vec<tokio::sync::oneshot::Sender<()>>,
    closing: &mut bool,
    socket_dead: &mut bool,
    fut: F,
) -> Result<T, Error>
where
    F: std::future::Future<Output = T>,
{
    let deadline = tokio::time::sleep(CANCEL_STOP_WAIT);
    tokio::pin!(deadline);
    tokio::pin!(fut);
    loop {
        tokio::select! {
            out = &mut fut => return Ok(out),
            cmd = cmd_rx.recv() => match cmd {
                Some(SessionCmd::CancelQuery { reply }) => {
                    let _ = reply.send(Ok(false));
                }
                Some(SessionCmd::Orphan) => {}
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
                Some(SessionCmd::Close { ack }) => {
                    if let Some(ack) = ack {
                        close_acks.push(ack);
                    }
                    *closing = true;
                    return Err(err_lost());
                }
                None => {
                    *closing = true;
                    return Err(err_lost());
                }
            },
            () = lease.cancelled() => {
                *closing = true;
                return Err(err_lost());
            }
            () = &mut deadline => {
                *closing = true;
                *socket_dead = true;
                return Err(err_lost());
            }
        }
    }
}

/// Runs a cleanup statement (`ROLLBACK`, `ROLLBACK TO SAVEPOINT`, `RELEASE SAVEPOINT`).
/// Never checks `ctrl.canceled` and never sends a wire `CancelRequest`.
async fn run_cleanup_stmt(actor: &mut SessionActor, sql: &str, pw: &[u8]) -> Result<(), Error> {
    let mut reader = match drive_cleanup(
        &mut actor.cmd_rx,
        &actor.lease,
        &mut actor.close_acks,
        &mut actor.closing,
        &mut actor.socket_dead,
        PgRowReader::start(&mut actor.stream, &mut actor.state, sql, &[], pw),
    )
    .await?
    {
        Ok(r) => r,
        Err((Some(stmt_err), _)) => {
            actor.closing = true;
            actor.socket_dead = true;
            return Err(stmt_to_error(stmt_err));
        }
        Err((None, _)) => {
            actor.closing = true;
            actor.socket_dead = true;
            return Err(err_lost());
        }
    };
    if !reader.done {
        let drained = drive_cleanup(
            &mut actor.cmd_rx,
            &actor.lease,
            &mut actor.close_acks,
            &mut actor.closing,
            &mut actor.socket_dead,
            reader.drain_to_ready(&mut actor.stream, &mut actor.state, pw),
        )
        .await?;
        if drained.is_err() {
            actor.closing = true;
            actor.socket_dead = true;
            return Err(err_lost());
        }
    }
    actor.tx_state.update_status(actor.state.tx_status);
    if let Some(err) = reader.error {
        return Err(stmt_to_error(err));
    }
    Ok(())
}

async fn enter_seq(
    actor: &mut SessionActor,
    ctrl: &mut RunControl<'_>,
    target: &CancelTarget,
    pw: &[u8],
    wrap: RoWrap,
    steps: &[&str],
) -> Result<RoWrap, Error> {
    for (idx, sql) in steps.iter().enumerate() {
        match run_enter_stmt(actor, ctrl, target, sql, pw).await {
            Ok(()) => {}
            Err(err) => {
                let need_cleanup =
                    idx > 0 || (matches!(wrap, RoWrap::Idle) && !actor.socket_dead && !actor.closing && actor.state.tx_status != b'I');
                if need_cleanup {
                    exit_read_only(actor, ctrl, pw, wrap).await;
                }
                return Err(err);
            }
        }
        if ctrl.canceled {
            exit_read_only(actor, ctrl, pw, wrap).await;
            return Err(err_canceled());
        }
    }
    Ok(wrap)
}

pub(super) async fn enter_read_only(
    actor: &mut SessionActor,
    ctrl: &mut RunControl<'_>,
    target: &CancelTarget,
    pw: &[u8],
) -> Result<RoWrap, Error> {
    if actor.state.tx_status == b'I' {
        enter_seq(actor, ctrl, target, pw, RoWrap::Idle, &[BEGIN_RO_CMD, SET_BYTEA_HEX_CMD]).await
    } else {
        enter_seq(actor, ctrl, target, pw, RoWrap::Savepoint, &[SAVEPOINT_CMD, SET_RO_CMD, SET_BYTEA_HEX_CMD]).await
    }
}

pub(super) async fn exit_read_only(actor: &mut SessionActor, ctrl: &mut RunControl<'_>, pw: &[u8], wrap: RoWrap) {
    // Wait for any in-flight wire cancel to finish before sending cleanup statements.
    if !ctrl.await_pending_cancel().await {
        actor.closing = true;
        actor.socket_dead = true;
        return;
    }
    if actor.socket_dead || actor.closing {
        return;
    }
    match wrap {
        RoWrap::Idle => {
            if run_cleanup_stmt(actor, ROLLBACK_CMD, pw).await.is_err() {
                actor.closing = true;
                actor.socket_dead = true;
            }
        }
        RoWrap::Savepoint => {
            let rb = run_cleanup_stmt(actor, ROLLBACK_SP_CMD, pw).await;
            let rel =
                if rb.is_ok() && !actor.socket_dead && !actor.closing { run_cleanup_stmt(actor, RELEASE_SP_CMD, pw).await } else { rb };
            if rel.is_err() {
                actor.closing = true;
                actor.socket_dead = true;
            }
        }
    }
}
