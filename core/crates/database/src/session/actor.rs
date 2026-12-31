//! Dedicated per-session actor task owning the socket, `TunnelForward`, `Lease`, and idle timer.

use std::sync::{Arc, Weak};
use std::time::SystemTime;

use fugue_platform::clock::Clock;
use tokio::sync::{mpsc, oneshot};

use crate::pg::{self, PgSessionState};
use crate::pool::{DedicatedSpec, Lease};
use crate::ports::TunnelForward;
use crate::service::Database;
use crate::session::run::{run_statements, ActiveRun};
use crate::session::{session_not_found, SessionCmd, Sessions, SESSION_IDLE_POLL, SESSION_IDLE_TIMEOUT};
use crate::transport::DbStream;

pub(super) struct SessionActor {
    pub(super) db: Weak<Database>,
    pub(super) sessions: Arc<Sessions>,
    pub(super) clock: Arc<dyn Clock>,
    pub(super) session_id: String,
    pub(super) conn_id: String,
    pub(super) stream: DbStream,
    pub(super) state: PgSessionState,
    pub(super) _forward: Option<TunnelForward>,
    pub(super) lease: Lease,
    pub(super) spec: DedicatedSpec,
    pub(super) cmd_rx: mpsc::UnboundedReceiver<SessionCmd>,
    pub(super) last_active: SystemTime,
    pub(super) closing: bool,
    pub(super) socket_dead: bool,
    pub(super) close_acks: Vec<oneshot::Sender<()>>,
}

impl SessionActor {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        db: &Arc<Database>,
        session_id: String,
        conn_id: String,
        stream: DbStream,
        state: PgSessionState,
        forward: Option<TunnelForward>,
        lease: Lease,
        spec: DedicatedSpec,
        cmd_rx: mpsc::UnboundedReceiver<SessionCmd>,
    ) -> Self {
        let clock = Arc::clone(&db.parts.clock);
        let sessions = Arc::clone(&db.sessions);
        let last_active = clock.now();
        Self {
            db: Arc::downgrade(db),
            sessions,
            clock,
            session_id,
            conn_id,
            stream,
            state,
            _forward: forward,
            lease,
            spec,
            cmd_rx,
            last_active,
            closing: false,
            socket_dead: false,
            close_acks: Vec::new(),
        }
    }

    pub(super) async fn run(mut self) {
        while !self.closing {
            let now = self.clock.now();
            let deadline = self.last_active + SESSION_IDLE_TIMEOUT;
            if now >= deadline {
                break;
            }
            let wait = deadline.duration_since(now).unwrap_or_default().min(SESSION_IDLE_POLL);
            tokio::select! {
                cmd = self.cmd_rx.recv() => {
                    match cmd {
                        Some(SessionCmd::RunQuery { conn, page_rows, acknowledged_warning, sql, caller_cancel, reply }) => {
                            let Some(db) = self.db.upgrade() else {
                                let _ = reply.send(Err(session_not_found()));
                                self.closing = true;
                                break;
                            };
                            let active = ActiveRun { conn: *conn, page_rows, acknowledged_warning, sql, caller_cancel, reply };
                            run_statements(&mut self, &db, active).await;
                            self.last_active = self.clock.now();
                        }
                        Some(SessionCmd::CancelQuery { reply }) => {
                            let _ = reply.send(Ok(false));
                        }
                        Some(SessionCmd::Close { ack }) => {
                            if let Some(ack) = ack {
                                self.close_acks.push(ack);
                            }
                            self.closing = true;
                        }
                        None => {
                            self.closing = true;
                        }
                    }
                }
                () = self.lease.cancelled() => {
                    self.closing = true;
                }
                () = tokio::time::sleep(wait) => {}
            }
        }

        self.sessions.finish_session(&self.session_id, &self.conn_id);
        if !self.socket_dead {
            pg::terminate_conn(&mut self.stream).await;
        }
        // Drain any pending commands queued just as the actor closed.
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            match cmd {
                SessionCmd::RunQuery { reply, .. } => {
                    let _ = reply.send(Err(session_not_found()));
                }
                SessionCmd::CancelQuery { reply } => {
                    let _ = reply.send(Err(session_not_found()));
                }
                SessionCmd::Close { ack } => {
                    if let Some(ack) = ack {
                        self.close_acks.push(ack);
                    }
                }
            }
        }
        drop(self.stream);
        drop(self._forward.take());
        self.lease.release();
        for ack in self.close_acks.drain(..) {
            let _ = ack.send(());
        }
    }
}
