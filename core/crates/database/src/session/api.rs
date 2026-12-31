//! Public `Database` methods for query sessions: `open_session`, `close_session`, `run_query`,
//! and `cancel_query`.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::{split, Dialect};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::connect::RawConn;
use crate::model::{Connection, Engine};
use crate::service::{locked, Database};
use crate::session::actor::SessionActor;
use crate::session::{
    session_not_found, session_unimplemented, RunInput, RunOutput, SessionCmd, SessionHandle, SessionInfo, MAX_SQL_BYTES, MAX_STATEMENTS,
};

impl Database {
    /// Opens a dedicated PostgreSQL session with its own `TunnelForward`, outside the pool's 4.
    /// Holds a pool `Lease` for its whole life.
    pub async fn open_session(self: &Arc<Self>, conn_id: &str, workspace_id: &str, database: &str) -> Result<SessionInfo, Error> {
        self.require_open()?;
        let epoch = self.require_unlocked()?;
        let (conn, _) = self.load(conn_id, workspace_id).await?;
        if conn.engine != Engine::Postgres {
            return Err(session_unimplemented("MySQL sessions are not yet implemented"));
        }
        if !database.is_empty() && database != conn.settings.database {
            return Err(session_unimplemented("sessions on another database are not yet implemented"));
        }

        let reservation = self.sessions.reserve(conn_id)?;
        let open_cancel = reservation.cancel.clone();

        let lease = tokio::select! {
            res = self.acquire(conn_id, workspace_id) => res?,
            () = open_cancel.cancelled() => return Err(locked_or_closed(&self.parts.vault, &epoch)),
        };

        let (db_conn, spec) = lease.handle().open_dedicated(&open_cancel).await?;
        if !database.is_empty() && database != spec.conn.settings.database {
            return Err(session_unimplemented("sessions on another database are not yet implemented"));
        }
        let (stream, state, forward) = match db_conn.raw {
            RawConn::Postgres { stream, state } => (stream, state, db_conn.forward),
            RawConn::MySql { .. } => {
                return Err(session_unimplemented("MySQL sessions are not yet implemented"));
            }
        };

        // Re-check vault epoch and lease before registering the session (Rule 2).
        if open_cancel.is_cancelled() || lease.handle().is_cancelled() || self.parts.vault.with_unlocked(&epoch, || Ok(())).is_err() {
            return Err(locked_or_closed(&self.parts.vault, &epoch));
        }

        let session_id = self.new_id("create a session id")?;
        let (tx, rx) = mpsc::unbounded_channel();
        let handle = SessionHandle { conn_id: conn_id.to_owned(), workspace_id: workspace_id.to_owned(), tx };
        // Hold a tracker token across commit_open and spawn so Database::close cannot return before
        // the actor task exists.
        let spawn_token = self.sessions.tasks.token();
        if !self.sessions.commit_open(reservation, session_id.clone(), handle) {
            return Err(locked_or_closed(&self.parts.vault, &epoch));
        }

        let actor = SessionActor::new(self, session_id.clone(), conn_id.to_owned(), stream, state, forward, lease, spec, rx);
        self.sessions.tasks.spawn(actor.run());
        drop(spawn_token);
        Ok(SessionInfo { session_id, connection_id: conn_id.to_owned() })
    }

    /// Closes a session and waits for its task to send `CancelRequest` (if running) and exit.
    /// Closing an unknown session (or another workspace's session) succeeds (Rule 1).
    pub async fn close_session(&self, session_id: &str, workspace_id: &str) -> Result<(), Error> {
        let _epoch = self.require_unlocked()?;
        let Some(handle) = self.sessions.get(session_id) else { return Ok(()) };
        if handle.workspace_id != workspace_id {
            return Ok(());
        }
        self.check_session_conn_visible(&handle.conn_id, workspace_id).await?;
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
            caller_cancel,
            reply: reply_tx,
        };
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

    async fn resolve_session(&self, session_id: &str, workspace_id: &str) -> Result<(SessionHandle, Connection), Error> {
        let handle = self.sessions.get(session_id).ok_or_else(session_not_found)?;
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
