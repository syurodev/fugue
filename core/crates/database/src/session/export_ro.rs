//! Read-only transaction wrapper helpers for `session::export`.
//!
//! Idle sessions wrap the export in `BEGIN READ ONLY` / `ROLLBACK`. Inside an active user
//! transaction, the export wraps itself in `SAVEPOINT fugue_export` / `SET TRANSACTION READ ONLY`,
//! then always exits with `ROLLBACK TO SAVEPOINT fugue_export` and `RELEASE SAVEPOINT
//! fugue_export` so the user's transaction stays exactly as it was and remains usable.

use fugue_platform::errcode::{Code, Error};

use crate::pg::query::{PgRowReader, StatementError};
use crate::session::actor::SessionActor;
use crate::session::control::{drive_io, CancelPolicy, CancelTarget, DriveOutcome, RunControl};

const SAVEPOINT_CMD: &str = "SAVEPOINT fugue_export";
const SET_RO_CMD: &str = "SET TRANSACTION READ ONLY";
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

async fn run_control_stmt(
    actor: &mut SessionActor,
    ctrl: &mut RunControl<'_>,
    target: &CancelTarget,
    sql: &str,
    pw: &[u8],
    policy: CancelPolicy,
) -> Result<(), Error> {
    let start_fut = PgRowReader::start(&mut actor.stream, &mut actor.state, sql, &[], pw);
    let mut reader =
        match drive_io(target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, start_fut, false, policy)
            .await
        {
            DriveOutcome::Done(Ok(r)) => r,
            DriveOutcome::Done(Err((Some(stmt_err), _))) => {
                actor.closing = true;
                actor.socket_dead = true;
                return Err(stmt_to_error(stmt_err));
            }
            DriveOutcome::Done(Err((None, _))) | DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => {
                actor.closing = true;
                actor.socket_dead = true;
                return Err(err_lost());
            }
        };
    if !reader.done {
        let drain_fut = reader.drain_to_ready(&mut actor.stream, &mut actor.state, pw);
        match drive_io(target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, drain_fut, false, policy)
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
    if ctrl.canceled {
        return Err(err_canceled());
    }
    Ok(())
}

pub(super) async fn enter_read_only(
    actor: &mut SessionActor,
    ctrl: &mut RunControl<'_>,
    target: &CancelTarget,
    pw: &[u8],
) -> Result<RoWrap, Error> {
    if actor.state.tx_status == b'I' {
        match run_control_stmt(actor, ctrl, target, BEGIN_RO_CMD, pw, CancelPolicy::WireCancel).await {
            Ok(()) => Ok(RoWrap::Idle),
            Err(err) => {
                if !actor.socket_dead && !actor.closing && actor.state.tx_status != b'I' {
                    let _ = run_control_stmt(actor, ctrl, target, ROLLBACK_CMD, pw, CancelPolicy::IgnoreCallerCancel).await;
                }
                Err(err)
            }
        }
    } else {
        run_control_stmt(actor, ctrl, target, SAVEPOINT_CMD, pw, CancelPolicy::WireCancel).await?;
        if let Err(err) = run_control_stmt(actor, ctrl, target, SET_RO_CMD, pw, CancelPolicy::WireCancel).await {
            exit_read_only(actor, ctrl, target, pw, RoWrap::Savepoint).await;
            return Err(err);
        }
        Ok(RoWrap::Savepoint)
    }
}

pub(super) async fn exit_read_only(actor: &mut SessionActor, ctrl: &mut RunControl<'_>, target: &CancelTarget, pw: &[u8], wrap: RoWrap) {
    if actor.socket_dead || actor.closing {
        return;
    }
    match wrap {
        RoWrap::Idle => {
            if run_control_stmt(actor, ctrl, target, ROLLBACK_CMD, pw, CancelPolicy::IgnoreCallerCancel).await.is_err() {
                actor.closing = true;
                actor.socket_dead = true;
            }
        }
        RoWrap::Savepoint => {
            let rb = run_control_stmt(actor, ctrl, target, ROLLBACK_SP_CMD, pw, CancelPolicy::IgnoreCallerCancel).await;
            let rel = if rb.is_ok() && !actor.socket_dead && !actor.closing {
                run_control_stmt(actor, ctrl, target, RELEASE_SP_CMD, pw, CancelPolicy::IgnoreCallerCancel).await
            } else {
                rb
            };
            if rel.is_err() {
                actor.closing = true;
                actor.socket_dead = true;
            }
        }
    }
}
