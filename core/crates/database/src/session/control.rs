//! Cancellation, busy-reject, close, lease-cancel, and 30s stop-deadline controller for an active
//! `RunQuery` execution inside the owning `SessionActor` task.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use fugue_platform::errcode::{Code, Error};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Sleep;
use tokio_util::sync::CancellationToken;

use crate::pg;
use crate::pool::{DedicatedSpec, Lease};
use crate::session::actor::SessionActor;
use crate::session::{SessionCmd, CANCEL_STOP_WAIT};

pub(super) enum StartOutcome<T> {
    Done(T),
    CanceledBeforeStart,
    TimedOut,
}

struct StartedFut<'a, F> {
    fut: Pin<&'a mut F>,
    started: &'a AtomicBool,
}

impl<F: Future> Future for StartedFut<'_, F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.started.store(true, Ordering::Relaxed);
        self.fut.as_mut().poll(cx)
    }
}

pub(super) struct CancelTarget {
    spec: DedicatedSpec,
    has_key: bool,
    pid: i32,
    key: i32,
}

impl CancelTarget {
    pub(super) fn from_actor(actor: &SessionActor) -> Self {
        Self { spec: actor.spec.clone(), has_key: actor.state.has_backend_key, pid: actor.state.process_id, key: actor.state.secret_key }
    }
}

pub(super) struct RunControl<'a> {
    caller_cancel: &'a CancellationToken,
    pub(super) canceled: bool,
    pending_cancel: Option<JoinHandle<bool>>,
    cancel_deadline: Option<Pin<Box<Sleep>>>,
}

impl<'a> RunControl<'a> {
    pub(super) fn new(caller_cancel: &'a CancellationToken) -> Self {
        Self { caller_cancel, canceled: false, pending_cancel: None, cancel_deadline: None }
    }

    fn trigger_wire_cancel(&mut self, target: &CancelTarget) {
        if self.canceled {
            return;
        }
        self.canceled = true;
        self.cancel_deadline = Some(Box::pin(tokio::time::sleep(CANCEL_STOP_WAIT)));
        if target.has_key {
            let (ssh, conn, tls_cfg) = (target.spec.ssh.clone(), target.spec.conn.clone(), target.spec.tls_cfg.clone());
            let (pid, key) = (target.pid, target.key);
            self.pending_cancel =
                Some(tokio::spawn(async move { pg::send_cancel_request(ssh.as_deref(), &conn, tls_cfg, pid, key).await }));
        }
    }

    pub(super) fn poll_between_statements(&mut self, actor: &mut SessionActor) {
        if self.caller_cancel.is_cancelled() {
            self.canceled = true;
        }
        if actor.lease.handle().is_cancelled() {
            actor.closing = true;
            self.canceled = true;
        }
        while let Ok(cmd) = actor.cmd_rx.try_recv() {
            match cmd {
                SessionCmd::RunQuery { reply, .. } => {
                    let _ = reply.send(Err(Error::new(Code::DatabaseSessionBusy, "the session is running a statement")));
                }
                SessionCmd::CancelQuery { reply } => {
                    self.canceled = true;
                    let _ = reply.send(Ok(true));
                }
                SessionCmd::Close { ack } => {
                    if let Some(ack) = ack {
                        actor.close_acks.push(ack);
                    }
                    actor.closing = true;
                    self.canceled = true;
                }
            }
        }
    }

    /// Waits for any in-flight cancel connection to close. Returns `true` when no cancel was sent
    /// or the server closed the cancel connection (EOF); `false` if the cancel timed out or failed.
    pub(super) async fn await_pending_cancel(&mut self) -> bool {
        match self.pending_cancel.take() {
            Some(handle) => handle.await.unwrap_or(false),
            None => true,
        }
    }
}

/// Drives `PgRowReader::start` inside the session actor. If a cancel or close arrives before the
/// future's first poll, returns [`StartOutcome::CanceledBeforeStart`] without sending any SQL.
#[allow(clippy::too_many_arguments)]
pub(super) async fn drive_start<F, T>(
    target: &CancelTarget,
    cmd_rx: &mut mpsc::UnboundedReceiver<SessionCmd>,
    lease: &Lease,
    close_acks: &mut Vec<oneshot::Sender<()>>,
    closing: &mut bool,
    ctrl: &mut RunControl<'_>,
    fut: F,
) -> StartOutcome<T>
where
    F: Future<Output = T>,
{
    let started = AtomicBool::new(false);
    let mut cmd_closed = false;
    let mut pinned = std::pin::pin!(fut);
    loop {
        let mut guard = StartedFut { fut: pinned.as_mut(), started: &started };
        tokio::select! {
            out = &mut guard, if !ctrl.canceled || started.load(Ordering::Relaxed) => return StartOutcome::Done(out),
            cmd = cmd_rx.recv(), if !cmd_closed => {
                let Some(cmd) = cmd else {
                    cmd_closed = true;
                    *closing = true;
                    if !started.load(Ordering::Relaxed) {
                        ctrl.canceled = true;
                        return StartOutcome::CanceledBeforeStart;
                    }
                    ctrl.trigger_wire_cancel(target);
                    continue;
                };
                match cmd {
                    SessionCmd::RunQuery { reply, .. } => {
                        let _ = reply.send(Err(Error::new(Code::DatabaseSessionBusy, "the session is running a statement")));
                    }
                    SessionCmd::CancelQuery { reply } => {
                        let _ = reply.send(Ok(true));
                        if !started.load(Ordering::Relaxed) {
                            ctrl.canceled = true;
                            return StartOutcome::CanceledBeforeStart;
                        }
                        ctrl.trigger_wire_cancel(target);
                    }
                    SessionCmd::Close { ack } => {
                        if let Some(ack) = ack {
                            close_acks.push(ack);
                        }
                        *closing = true;
                        if !started.load(Ordering::Relaxed) {
                            ctrl.canceled = true;
                            return StartOutcome::CanceledBeforeStart;
                        }
                        ctrl.trigger_wire_cancel(target);
                    }
                }
            }
            () = ctrl.caller_cancel.cancelled(), if !ctrl.canceled => {
                if !started.load(Ordering::Relaxed) {
                    ctrl.canceled = true;
                    return StartOutcome::CanceledBeforeStart;
                }
                ctrl.trigger_wire_cancel(target);
            }
            () = lease.cancelled(), if !*closing => {
                *closing = true;
                if !started.load(Ordering::Relaxed) {
                    ctrl.canceled = true;
                    return StartOutcome::CanceledBeforeStart;
                }
                ctrl.trigger_wire_cancel(target);
            }
            () = async {
                match &mut ctrl.cancel_deadline {
                    Some(sleep) => sleep.as_mut().await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                *closing = true;
                return StartOutcome::TimedOut;
            }
        }
    }
}

/// Drives one protocol future to completion inside the session actor while reacting to cancel,
/// close, lease cancellation, busy `RunQuery` calls, and the 30s post-cancel stop deadline.
pub(super) async fn drive_io<F, T>(
    target: &CancelTarget,
    cmd_rx: &mut mpsc::UnboundedReceiver<SessionCmd>,
    lease: &Lease,
    close_acks: &mut Vec<oneshot::Sender<()>>,
    closing: &mut bool,
    ctrl: &mut RunControl<'_>,
    fut: F,
) -> Option<T>
where
    F: Future<Output = T>,
{
    let mut cmd_closed = false;
    let mut pinned = std::pin::pin!(fut);
    loop {
        tokio::select! {
            out = &mut pinned => return Some(out),
            cmd = cmd_rx.recv(), if !cmd_closed => match cmd {
                Some(SessionCmd::RunQuery { reply, .. }) => {
                    let _ = reply.send(Err(Error::new(Code::DatabaseSessionBusy, "the session is running a statement")));
                }
                Some(SessionCmd::CancelQuery { reply }) => {
                    ctrl.trigger_wire_cancel(target);
                    let _ = reply.send(Ok(true));
                }
                Some(SessionCmd::Close { ack }) => {
                    if let Some(ack) = ack {
                        close_acks.push(ack);
                    }
                    *closing = true;
                    ctrl.trigger_wire_cancel(target);
                }
                None => {
                    cmd_closed = true;
                    *closing = true;
                    ctrl.trigger_wire_cancel(target);
                }
            },
            () = ctrl.caller_cancel.cancelled(), if !ctrl.canceled => {
                ctrl.trigger_wire_cancel(target);
            }
            () = lease.cancelled(), if !*closing => {
                *closing = true;
                ctrl.trigger_wire_cancel(target);
            }
            () = async {
                match &mut ctrl.cancel_deadline {
                    Some(sleep) => sleep.as_mut().await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                *closing = true;
                return None;
            }
        }
    }
}
