//! Public `Database` methods for query sessions: `open_session`, `close_session`, `run_query`,
//! `fetch_page`, `fetch_cell`, `cancel_query`, `transaction_state`, `commit`, and `rollback`.

use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::{split, Dialect};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::connect::RawConn;
use crate::model::{Connection, Engine};
use crate::service::{locked, Database};
use crate::session::actor::SessionActor;
use crate::session::cells::{CellKey, CellStore};
use crate::session::{
    cursor_expired, session_not_found, session_unimplemented, CellData, QueryResult, RunExtra, RunInput, RunOutput, SessionCmd,
    SessionHandle, SessionInfo, TxAtomic, TxState, MAX_SQL_BYTES, MAX_STATEMENTS,
};

impl Database {
    /// Opens a dedicated PostgreSQL session with its own `TunnelForward`, outside the pool's 4.
    /// Holds a pool `Lease` for its whole life.
    pub async fn open_session(self: &Arc<Self>, conn_id: &str, workspace_id: &str, database: &str) -> Result<SessionInfo, Error> {
        self.open_session_owned(conn_id, workspace_id, database, "").await
    }

    /// Opens a dedicated PostgreSQL session bound to `owner` (the host connection id).
    /// When `owner` closes via [`Database::connection_closed`], the session is orphaned for
    /// [`crate::SESSION_ORPHAN_GRACE`] before closing (FUG-313).
    pub async fn open_session_owned(
        self: &Arc<Self>,
        conn_id: &str,
        workspace_id: &str,
        database: &str,
        owner: &str,
    ) -> Result<SessionInfo, Error> {
        self.require_open()?;
        let epoch = self.require_unlocked()?;
        let (conn, _) = self.load(conn_id, workspace_id).await?;
        if conn.engine != Engine::Postgres {
            return Err(session_unimplemented("MySQL sessions are not yet implemented"));
        }
        if !database.is_empty() && database != conn.settings.database {
            return Err(session_unimplemented("sessions on another database are not yet implemented"));
        }

        let reservation = self.sessions.reserve(conn_id, owner)?;
        let open_cancel = reservation.cancel.clone();

        let lease = tokio::select! {
            res = self.acquire(conn_id, workspace_id) => res?,
            () = open_cancel.cancelled() => return Err(locked_or_closed(&self.parts.vault, &epoch)),
        };

        let (db_conn, spec) = lease.handle().open_dedicated(&open_cancel).await?;
        if !database.is_empty() && database != spec.conn.settings.database {
            return Err(session_unimplemented("sessions on another database are not yet implemented"));
        }
        let (mut stream, state, forward) = match db_conn.raw {
            RawConn::Postgres { stream, state } => (stream, state, db_conn.forward),
            RawConn::MySql { .. } => {
                return Err(session_unimplemented("MySQL sessions are not yet implemented"));
            }
        };

        // Re-check vault epoch and lease before registering the session (Rule 2).
        if open_cancel.is_cancelled() || lease.handle().is_cancelled() || self.parts.vault.with_unlocked(&epoch, || Ok(())).is_err() {
            crate::pg::terminate_conn(&mut stream).await;
            return Err(locked_or_closed(&self.parts.vault, &epoch));
        }

        let session_id = self.new_id("create a session id")?;
        let (tx, rx) = mpsc::unbounded_channel();
        let cells = Arc::new(Mutex::new(CellStore::new(Arc::clone(&self.sessions.cell_budget))));
        let tx_state = TxAtomic::new(state.tx_status);
        let session_cancel = CancellationToken::new();
        let owner_cancel = session_cancel.child_token();
        let handle = SessionHandle {
            conn_id: conn_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            database: database.to_owned(),
            tx,
            cells: Arc::clone(&cells),
            tx_state: Arc::clone(&tx_state),
            session_cancel: session_cancel.clone(),
            owner_cancel,
        };
        // Hold a tracker token across commit_open and spawn so Database::close cannot return before
        // the actor task exists.
        let spawn_token = self.sessions.tasks.token();
        if !self.sessions.commit_open(reservation, session_id.clone(), handle, owner) {
            crate::pg::terminate_conn(&mut stream).await;
            return Err(locked_or_closed(&self.parts.vault, &epoch));
        }

        let actor = SessionActor::new(
            self,
            session_id.clone(),
            conn_id.to_owned(),
            stream,
            state,
            forward,
            lease,
            spec,
            rx,
            cells,
            tx_state,
            session_cancel,
        );
        self.sessions.tasks.spawn(actor.run());
        drop(spawn_token);
        Ok(SessionInfo { session_id, connection_id: conn_id.to_owned() })
    }

    /// Reclaims an orphaned session for `owner` when it matches `workspace_id` and its connection
    /// is still visible. While the current owner is connected, ownership does not change (FUG-313).
    pub async fn reclaim_session(&self, session_id: &str, workspace_id: &str, owner: &str) {
        if owner.is_empty() || self.require_unlocked().is_err() {
            return;
        }
        let Some(handle) = self.sessions.get_live(session_id, self.parts.clock.now()) else { return };
        if handle.workspace_id != workspace_id {
            return;
        }
        if self.check_session_conn_visible(&handle.conn_id, workspace_id).await.is_err() {
            return;
        }
        let _ = self.sessions.reclaim(session_id, workspace_id, owner, self.parts.clock.now());
    }

    /// Handles a closed host connection without blocking: drops its export grants, cancels its
    /// opening sessions, interrupts running statements/counts/exports, and starts the orphan grace
    /// countdown for its live sessions (FUG-313).
    pub fn connection_closed(&self, owner: &str) {
        if owner.is_empty() {
            return;
        }
        self.grants.remove_owner(owner);
        self.sessions.on_owner_closed(owner, self.parts.clock.now());
    }

    /// Closes a session and waits for its task to send `CancelRequest` (if running) and exit.
    /// Closing an unknown session (or another workspace's session) succeeds (Rule 1).
    pub async fn close_session(&self, session_id: &str, workspace_id: &str) -> Result<(), Error> {
        let _epoch = self.require_unlocked()?;
        let Some(handle) = self.sessions.get_live(session_id, self.parts.clock.now()) else { return Ok(()) };
        if handle.workspace_id != workspace_id {
            return Ok(());
        }
        self.check_session_conn_visible(&handle.conn_id, workspace_id).await?;
        handle.session_cancel.cancel();
        let (ack_tx, ack_rx) = oneshot::channel();
        if handle.tx.send(SessionCmd::Close { ack: Some(ack_tx) }).is_ok() {
            let _ = ack_rx.await;
        }
        Ok(())
    }

    /// Runs one or more PostgreSQL statements on the session's dedicated connection.
    /// Dropping the returned future triggers `CancelRequest` without dropping the socket mid-read.
    pub async fn run_query(self: &Arc<Self>, input: RunInput) -> Result<RunOutput, Error> {
        let _epoch = self.require_unlocked()?;
        if input.sql.len() > MAX_SQL_BYTES {
            return Err(Error::new(Code::DatabaseSQLTooLarge, "the SQL is too large"));
        }
        let (handle, conn) = self.resolve_session(&input.session_id, &input.workspace_id).await?;
        let stmts = split(&input.sql, Dialect::Postgres);
        if stmts.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "the SQL has no statement"));
        }
        if stmts.len() > MAX_STATEMENTS {
            return Err(Error::new(Code::DatabaseSQLTooLarge, "the SQL has too many statements"));
        }

        let caller_cancel = CancellationToken::new();
        let _drop_guard = caller_cancel.clone().drop_guard();
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = SessionCmd::RunQuery {
            conn: Box::new(conn),
            page_rows: input.page_rows,
            acknowledged_warning: input.acknowledged_warning,
            sql: input.sql,
            extra: RunExtra::default(),
            caller_cancel,
            reply: reply_tx,
        };
        if handle.tx.send(cmd).is_err() {
            return Err(session_not_found());
        }
        reply_rx.await.map_err(|_| session_not_found())?
    }

    /// Reads the next page from the session's active cursor (Rules 3–6).
    pub async fn fetch_page(&self, session_id: &str, workspace_id: &str, query_id: &str, page_rows: usize) -> Result<QueryResult, Error> {
        let _epoch = self.require_unlocked()?;
        let (handle, _) = self.resolve_session(session_id, workspace_id).await?;
        let caller_cancel = CancellationToken::new();
        let _drop_guard = caller_cancel.clone().drop_guard();
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = SessionCmd::FetchPage { query_id: query_id.to_owned(), page_rows, caller_cancel, reply: reply_tx };
        if handle.tx.send(cmd).is_err() {
            return Err(session_not_found());
        }
        reply_rx.await.map_err(|_| session_not_found())?
    }

    /// Reads a retained truncated cell from the latest run. Answers while a statement runs (Rule 7).
    pub async fn fetch_cell(
        &self,
        session_id: &str,
        workspace_id: &str,
        query_id: &str,
        result_index: u32,
        row: u64,
        column: u32,
    ) -> Result<CellData, Error> {
        let _epoch = self.require_unlocked()?;
        let (handle, _) = self.resolve_session(session_id, workspace_id).await?;
        let key = CellKey { query_id: query_id.to_owned(), result_index, row, column };
        let out = handle.cells.lock().unwrap_or_else(PoisonError::into_inner).get(&key).ok_or_else(cursor_expired);
        out
    }

    /// Returns the session's transaction state immediately, even while a statement runs (Rule 8).
    pub async fn transaction_state(&self, session_id: &str, workspace_id: &str) -> Result<TxState, Error> {
        let _epoch = self.require_unlocked()?;
        let (handle, _) = self.resolve_session(session_id, workspace_id).await?;
        Ok(handle.tx_state.snapshot())
    }

    /// Closes any open cursor and commits the session's transaction (Rule 9).
    pub async fn commit(&self, session_id: &str, workspace_id: &str) -> Result<TxState, Error> {
        self.end_tx(session_id, workspace_id, true).await
    }

    /// Closes any open cursor and rolls back the session's transaction (Rule 9).
    pub async fn rollback(&self, session_id: &str, workspace_id: &str) -> Result<TxState, Error> {
        self.end_tx(session_id, workspace_id, false).await
    }

    async fn end_tx(&self, session_id: &str, workspace_id: &str, commit: bool) -> Result<TxState, Error> {
        let _epoch = self.require_unlocked()?;
        let (handle, _) = self.resolve_session(session_id, workspace_id).await?;
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = if commit { SessionCmd::Commit { reply: reply_tx } } else { SessionCmd::Rollback { reply: reply_tx } };
        if handle.tx.send(cmd).is_err() {
            return Err(session_not_found());
        }
        reply_rx.await.map_err(|_| session_not_found())?
    }

    /// Cancels the session's active run. Returns `Ok(false)` when nothing is running (Rule 4).
    pub async fn cancel_query(&self, session_id: &str, workspace_id: &str) -> Result<bool, Error> {
        let _epoch = self.require_unlocked()?;
        let (handle, _) = self.resolve_session(session_id, workspace_id).await?;
        let (reply_tx, reply_rx) = oneshot::channel();
        if handle.tx.send(SessionCmd::CancelQuery { reply: reply_tx }).is_err() {
            return Err(session_not_found());
        }
        #[cfg(test)]
        self.sessions.cancel_enqueued.notify_waiters();
        reply_rx.await.map_err(|_| session_not_found())?
    }

    pub(crate) async fn resolve_session(&self, session_id: &str, workspace_id: &str) -> Result<(SessionHandle, Connection), Error> {
        let handle = self.sessions.get_live(session_id, self.parts.clock.now()).ok_or_else(session_not_found)?;
        if handle.workspace_id != workspace_id {
            return Err(session_not_found());
        }
        let conn = self.check_session_conn_visible(&handle.conn_id, workspace_id).await?;
        Ok((handle, conn))
    }

    async fn check_session_conn_visible(&self, conn_id: &str, workspace_id: &str) -> Result<Connection, Error> {
        match self.load(conn_id, workspace_id).await {
            Ok((conn, _)) => Ok(conn),
            Err(err) if err.code() == Code::DatabaseNotFound => Err(session_not_found()),
            Err(err) => Err(err),
        }
    }
}

fn locked_or_closed(vault: &fugue_vault::Vault, epoch: &fugue_vault::Snapshot) -> Error {
    if vault.with_unlocked(epoch, || Ok(())).is_err() {
        locked()
    } else {
        Error::new(Code::Unavailable, "the session was closed")
    }
}
