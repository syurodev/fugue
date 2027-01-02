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

pub(super) enum DriveOutcome<T> {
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

/// Controls whether `caller_cancel` triggers a wire `CancelRequest`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CancelPolicy {
    WireCancel,
    IgnoreCallerCancel,
}

pub(super) struct RunControl<'a> {
    pub(super) caller_cancel: &'a CancellationToken,
    pub(super) canceled: bool,
    pub(super) saw_orphan: bool,
    pending_cancel: Option<JoinHandle<bool>>,
    cancel_deadline: Option<Pin<Box<Sleep>>>,
}

impl<'a> RunControl<'a> {
    pub(super) fn new(caller_cancel: &'a CancellationToken) -> Self {
        Self { caller_cancel, canceled: false, saw_orphan: false, pending_cancel: None, cancel_deadline: None }
    }

    pub(super) fn trigger_wire_cancel(&mut self, target: &CancelTarget) {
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

    pub(super) fn poll_between_statements(&mut self, actor: &mut SessionActor, policy: CancelPolicy) {
        if policy == CancelPolicy::WireCancel && (self.caller_cancel.is_cancelled() || self.saw_orphan) {
            self.canceled = true;
        }
        if actor.lease.handle().is_cancelled() {
            actor.closing = true;
            self.canceled = true;
        }
        while let Ok(cmd) = actor.cmd_rx.try_recv() {
            match cmd {
                SessionCmd::RunQuery { reply, .. } => {
                    let _ = reply.send(Err(busy_err()));
                }
                SessionCmd::FetchPage { reply, .. } => {
                    let _ = reply.send(Err(busy_err()));
                }
                SessionCmd::ExportResult { reply, .. } => {
                    let _ = reply.send(Err(busy_err()));
                }
                SessionCmd::Commit { reply } | SessionCmd::Rollback { reply } => {
                    let _ = reply.send(Err(busy_err()));
                }
                SessionCmd::CancelQuery { reply } => {
                    self.canceled = true;
                    let _ = reply.send(Ok(true));
                }
                SessionCmd::Orphan => {
                    self.saw_orphan = true;
                    if policy == CancelPolicy::WireCancel {
                        self.canceled = true;
                    }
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

fn busy_err() -> Error {
    Error::new(Code::DatabaseSessionBusy, "the session is running a statement")
}

fn handle_running_cmd(
    cmd: Option<SessionCmd>,
    cmd_closed: &mut bool,
    close_acks: &mut Vec<oneshot::Sender<()>>,
    closing: &mut bool,
    saw_orphan: &mut bool,
    policy: CancelPolicy,
) -> bool {
    match cmd {
        Some(SessionCmd::RunQuery { reply, .. }) => {
            let _ = reply.send(Err(busy_err()));
            false
        }
        Some(SessionCmd::FetchPage { reply, .. }) => {
            let _ = reply.send(Err(busy_err()));
            false
        }
        Some(SessionCmd::ExportResult { reply, .. }) => {
            let _ = reply.send(Err(busy_err()));
            false
        }
        Some(SessionCmd::Commit { reply } | SessionCmd::Rollback { reply }) => {
            let _ = reply.send(Err(busy_err()));
            false
        }
        Some(SessionCmd::CancelQuery { reply }) => {
            let _ = reply.send(Ok(true));
            true
        }
        Some(SessionCmd::Orphan) => {
            *saw_orphan = true;
            policy == CancelPolicy::WireCancel
        }
        Some(SessionCmd::Close { ack }) => {
            if let Some(ack) = ack {
                close_acks.push(ack);
            }
            *closing = true;
            true
        }
        None => {
            *cmd_closed = true;
            *closing = true;
            true
        }
    }
}

/// Runs a side future (such as the pooled column-source lookup) while keeping cancel, close,
/// busy-reject, and lease cancellation live. On interruption, sends the session's wire cancel
/// and returns `None` immediately without changing the statement's outcome.
pub(super) async fn drive_abortable<F, T>(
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
            cmd = cmd_rx.recv(), if !cmd_closed => {
                if handle_running_cmd(cmd, &mut cmd_closed, close_acks, closing, &mut ctrl.saw_orphan, CancelPolicy::WireCancel) {
                    ctrl.trigger_wire_cancel(target);
                    return None;
                }
            }
            () = ctrl.caller_cancel.cancelled(), if !ctrl.canceled => {
                ctrl.trigger_wire_cancel(target);
                return None;
            }
            () = lease.cancelled(), if !*closing => {
                *closing = true;
                ctrl.trigger_wire_cancel(target);
                return None;
            }
        }
    }
}

/// Drives one protocol future to completion inside the session actor while reacting to cancel,
/// close, lease cancellation, busy calls, and the 30s post-cancel stop deadline.
/// When `abort_before_poll` is `true`, a cancel/close arriving before the future's first poll
/// returns [`DriveOutcome::CanceledBeforeStart`] without polling `fut` or sending `CancelRequest`.
#[allow(clippy::too_many_arguments)]
pub(super) async fn drive_io<F, T>(
    target: &CancelTarget,
    cmd_rx: &mut mpsc::UnboundedReceiver<SessionCmd>,
    lease: &Lease,
    close_acks: &mut Vec<oneshot::Sender<()>>,
    closing: &mut bool,
    ctrl: &mut RunControl<'_>,
    fut: F,
    abort_before_poll: bool,
    policy: CancelPolicy,
) -> DriveOutcome<T>
where
    F: Future<Output = T>,
{
    let started = AtomicBool::new(!abort_before_poll);
    let mut cmd_closed = false;
    let mut pinned = std::pin::pin!(fut);
    let watch_caller = policy == CancelPolicy::WireCancel;
    let cancel_or_abort = |ctrl: &mut RunControl<'_>| -> bool {
        if !started.load(Ordering::Relaxed) {
            ctrl.canceled = true;
            true
        } else {
            ctrl.trigger_wire_cancel(target);
            false
        }
    };
    loop {
        let mut guard = StartedFut { fut: pinned.as_mut(), started: &started };
        tokio::select! {
            out = &mut guard, if !abort_before_poll || !ctrl.canceled || started.load(Ordering::Relaxed) => {
                return DriveOutcome::Done(out);
            }
            cmd = cmd_rx.recv(), if !cmd_closed => {
                if handle_running_cmd(cmd, &mut cmd_closed, close_acks, closing, &mut ctrl.saw_orphan, policy) && cancel_or_abort(ctrl) {
                    return DriveOutcome::CanceledBeforeStart;
                }
            }
            () = ctrl.caller_cancel.cancelled(), if watch_caller && !ctrl.canceled => {
                if cancel_or_abort(ctrl) {
                    return DriveOutcome::CanceledBeforeStart;
                }
            }
            () = lease.cancelled(), if !*closing => {
                *closing = true;
                if cancel_or_abort(ctrl) {
                    return DriveOutcome::CanceledBeforeStart;
                }
            }
            () = async {
                match &mut ctrl.cancel_deadline {
                    Some(sleep) => sleep.as_mut().await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                *closing = true;
                return DriveOutcome::TimedOut;
            }
        }
    }
}
