//! Dedicated per-session actor task owning the socket, `TunnelForward`, `Lease`, cursor, and idle timers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::pg::{self, PgSessionState};
use crate::pool::{DedicatedSpec, Lease};
use crate::ports::TunnelForward;
use crate::service::Database;
use crate::session::cells::CellStore;
use crate::session::cursor::OpenCursor;
use crate::session::run::{run_statements, ActiveRun};
use crate::session::tx::{close_cursor, fetch_page_from_cursor, run_tx_verb, CloseFor};
use crate::session::{
    session_not_found, SessionCmd, Sessions, TxAtomic, CURSOR_IDLE_TIMEOUT, SESSION_IDLE_POLL, SESSION_IDLE_TIMEOUT, SESSION_ORPHAN_POLL,
};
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
    /// Commands taken off `cmd_rx` during an idle-expiry close, handled first and in order. It only
    /// moves messages out of the channel, whose size the callers awaiting replies bound.
    pub(super) held: VecDeque<SessionCmd>,
    pub(super) last_active: SystemTime,
    pub(super) closing: bool,
    pub(super) socket_dead: bool,
    pub(super) ddl_in_tx: bool,
    pub(super) close_acks: Vec<oneshot::Sender<()>>,
    pub(super) cursor: Option<OpenCursor>,
    pub(super) cells: Arc<Mutex<CellStore>>,
    pub(super) tx_state: Arc<TxAtomic>,
    pub(super) session_cancel: CancellationToken,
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
        cells: Arc<Mutex<CellStore>>,
        tx_state: Arc<TxAtomic>,
        session_cancel: CancellationToken,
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
            held: VecDeque::new(),
            last_active,
            closing: false,
            socket_dead: false,
            ddl_in_tx: false,
            close_acks: Vec::new(),
            cursor: None,
            cells,
            tx_state,
            session_cancel,
        }
    }

    async fn handle(&mut self, cmd: SessionCmd) {
        match cmd {
            SessionCmd::RunQuery { conn, page_rows, acknowledged_warning, sql, extra, caller_cancel, reply } => {
                let Some(db) = self.db.upgrade() else {
                    let _ = reply.send(Err(session_not_found()));
                    self.closing = true;
                    return;
                };
                self.tx_state.set_running(true);
                // Rule 4 & 7: close cursor (observing ParameterStatus) and clear cells
                // BEFORE trust and warning checks.
                let pw = self.lease.handle().password().unwrap_or_default();
                let mut canceled = false;
                let _ = close_cursor(self, &pw, CloseFor::Run(&mut canceled)).await;
                self.cells.lock().unwrap_or_else(PoisonError::into_inner).clear();
                if !self.socket_dead {
                    let active = ActiveRun { conn: *conn, page_rows, acknowledged_warning, sql, extra, canceled, caller_cancel, reply };
                    run_statements(self, &db, active).await;
                } else {
                    let _ = reply.send(Err(fugue_platform::errcode::Error::new(
                        fugue_platform::errcode::Code::DatabaseUnreachable,
                        "the database connection was lost",
                    )));
                }
                self.tx_state.update_status(self.state.tx_status);
                self.tx_state.set_running(false);
                self.last_active = self.clock.now();
            }
            SessionCmd::FetchPage { query_id, page_rows, caller_cancel, reply } => {
                self.tx_state.set_running(true);
                let out = fetch_page_from_cursor(self, &query_id, page_rows, caller_cancel).await;
                self.tx_state.update_status(self.state.tx_status);
                self.tx_state.set_running(false);
                self.last_active = self.clock.now();
                let _ = reply.send(out);
            }
            SessionCmd::ExportResult { format, omit_header, sql, table, target, overwrite, caller_cancel, reply } => {
                let Some(db) = self.db.upgrade() else {
                    let _ = reply.send(Err(session_not_found()));
                    self.closing = true;
                    return;
                };
                self.tx_state.set_running(true);
                let pw = self.lease.handle().password().unwrap_or_default();
                let mut canceled = false;
                let _ = close_cursor(self, &pw, CloseFor::Run(&mut canceled)).await;
                let job = crate::session::export::ExportJob { format, omit_header, sql, table, target, overwrite, caller_cancel, reply };
                crate::session::export::run_export(self, &db, job, canceled).await;
                self.tx_state.update_status(self.state.tx_status);
                self.tx_state.set_running(false);
                self.last_active = self.clock.now();
            }
            SessionCmd::Commit { reply } => {
                self.tx_state.set_running(true);
                let _commit = crate::session::owner::CommitGuard::enter(&self.sessions, &self.session_id);
                let out = run_tx_verb(self, "COMMIT").await;
                drop(_commit);
                self.finish_ddl_tx();
                self.tx_state.update_status(self.state.tx_status);
                self.tx_state.set_running(false);
                self.last_active = self.clock.now();
                let _ = reply.send(out);
            }
            SessionCmd::Rollback { reply } => {
                self.tx_state.set_running(true);
                let out = run_tx_verb(self, "ROLLBACK").await;
                self.finish_ddl_tx();
                self.tx_state.update_status(self.state.tx_status);
                self.tx_state.set_running(false);
                self.last_active = self.clock.now();
                let _ = reply.send(out);
            }
            SessionCmd::CancelQuery { reply } => {
                let _ = reply.send(Ok(false));
            }
            SessionCmd::Orphan => {}
            SessionCmd::Close { ack } => {
                if let Some(ack) = ack {
                    self.close_acks.push(ack);
                }
                self.closing = true;
            }
        }
    }

    pub(super) fn finish_ddl_tx(&mut self) {
        if self.ddl_in_tx && self.state.tx_status == b'I' {
            self.ddl_in_tx = false;
            if let Some(db) = self.db.upgrade() {
                db.invalidate_catalog(&self.conn_id);
            }
        }
    }

    pub(super) async fn run(mut self) {
        while !self.closing {
            let now = self.clock.now();
            let sess_deadline = self.last_active + SESSION_IDLE_TIMEOUT;
            if now >= sess_deadline {
                break;
            }
            let mut wait = sess_deadline.duration_since(now).unwrap_or_default().min(SESSION_IDLE_POLL);
            if let Some(orphan_deadline) = self.sessions.orphan_deadline(&self.session_id) {
                if now >= orphan_deadline {
                    break;
                }
                wait = wait.min(orphan_deadline.duration_since(now).unwrap_or_default()).min(SESSION_ORPHAN_POLL);
            }
            if let Some(cur) = &self.cursor {
                let cur_deadline = cur.last_used + CURSOR_IDLE_TIMEOUT;
                if now >= cur_deadline {
                    let pw = self.lease.handle().password().unwrap_or_default();
                    let _ = close_cursor(&mut self, &pw, CloseFor::IdleExpiry).await;
                    continue;
                }
                wait = wait.min(cur_deadline.duration_since(now).unwrap_or(Duration::ZERO));
            }
            let cmd = match self.held.pop_front() {
                Some(cmd) => cmd,
                None => tokio::select! {
                    cmd = self.cmd_rx.recv() => match cmd {
                        Some(cmd) => cmd,
                        None => {
                            self.closing = true;
                            continue;
                        }
                    },
                    () = self.lease.cancelled() => {
                        self.closing = true;
                        continue;
                    }
                    () = tokio::time::sleep(wait) => continue,
                },
            };
            self.handle(cmd).await;
        }

        // Rule 10: drop any cursor/held rows without Sync so an open transaction rolls back.
        if self.ddl_in_tx {
            self.ddl_in_tx = false;
            if let Some(db) = self.db.upgrade() {
                db.invalidate_catalog(&self.conn_id);
            }
        }
        drop(self.cursor.take());
        self.session_cancel.cancel();
        self.cells.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.sessions.finish_session(&self.session_id, &self.conn_id);
        if !self.socket_dead {
            pg::terminate_conn(&mut self.stream).await;
        }
        while let Some(cmd) = self.held.pop_front().or_else(|| self.cmd_rx.try_recv().ok()) {
            match cmd {
                SessionCmd::RunQuery { reply, .. } => {
                    let _ = reply.send(Err(session_not_found()));
                }
                SessionCmd::FetchPage { reply, .. } => {
                    let _ = reply.send(Err(session_not_found()));
                }
                SessionCmd::ExportResult { reply, .. } => {
                    let _ = reply.send(Err(session_not_found()));
                }
                SessionCmd::Commit { reply } | SessionCmd::Rollback { reply } => {
                    let _ = reply.send(Err(session_not_found()));
                }
                SessionCmd::CancelQuery { reply } => {
                    let _ = reply.send(Err(session_not_found()));
                }
                SessionCmd::Orphan => {}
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
