//! Cancellation, busy-reject, close, lease-cancel, and 30s stop-deadline controller for an active
//! `RunQuery` execution inside the owning `SessionActor` task.

use std::future::Future;
use std::pin::Pin;

use fugue_platform::errcode::{Code, Error};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Sleep;
use tokio_util::sync::CancellationToken;

use crate::pg;
use crate::pool::{DedicatedSpec, Lease};
use crate::session::actor::SessionActor;
use crate::session::{SessionCmd, CANCEL_STOP_WAIT};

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
    pending_cancel: Option<JoinHandle<()>>,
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
            self.pending_cancel = Some(tokio::spawn(async move {
                pg::send_cancel_request(ssh.as_deref(), &conn, tls_cfg, pid, key).await;
            }));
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

    pub(super) async fn await_pending_cancel(&mut self) {
        if let Some(handle) = self.pending_cancel.take() {
            let _ = handle.await;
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
    let mut pinned = std::pin::pin!(fut);
    loop {
        tokio::select! {
            out = &mut pinned => return Some(out),
            cmd = cmd_rx.recv() => match cmd {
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
