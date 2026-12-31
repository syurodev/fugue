//! Query session manager, public types, and constants (DB-11 to DB-15, Rules 1–11).
//!
//! Each session owns one dedicated connection inside its own task (`actor.rs`). A request never
//! owns the socket, so a dropped request future cannot leave the protocol half-read.

mod actor;
mod api;
mod control;
mod run;

use std::collections::HashMap;
use std::error::Error as StdError;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::Kind;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use tokio_util::task::task_tracker::TaskTrackerToken;
use tokio_util::task::TaskTracker;

use crate::model::Connection;
pub use crate::pg::query::StatementError;
pub use crate::pg::value::{DbValue, DbValueKind, ResultColumn};

/// Maximum open (including opening) sessions per connection (Rule 10).
pub const MAX_SESSIONS_PER_CONNECTION: usize = 16;
/// Idle timeout for a session with no running statement (Rule 2).
pub const SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Poll interval for the idle deadline so an injected `FakeClock` can trigger expiry.
pub(crate) const SESSION_IDLE_POLL: Duration = Duration::from_secs(10);
/// Maximum SQL size accepted by `RunQuery` (1 MiB, Rule 10).
pub const MAX_SQL_BYTES: usize = 1 << 20;
/// Maximum number of statements accepted by `RunQuery` (Rule 10).
pub const MAX_STATEMENTS: usize = 1000;
/// Default first-page row count when `page_rows == 0`.
pub const DEFAULT_PAGE_ROWS: usize = 500;
/// Maximum first-page row count.
pub const MAX_PAGE_ROWS: usize = 5000;
/// Maximum row data bytes in a single page (16 MiB, Rule 10).
pub const MAX_PAGE_BYTES: usize = 16 << 20;
/// Maximum budget for one `RunQuery` response (< 24 MiB, Rule 11).
pub const MAX_RUN_RESPONSE_BYTES: usize = 24 << 20;
/// How long a session waits after sending `CancelRequest` before dropping the socket (Rule 5).
pub const CANCEL_STOP_WAIT: Duration = Duration::from_secs(30);

/// Carries `database.warning_required` reasons without SQL or server text (Rule 7).
#[derive(Debug)]
pub struct WarningRequired {
    pub reasons: Vec<String>,
}

impl fmt::Display for WarningRequired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the connection is prod and the statement writes")
    }
}

impl StdError for WarningRequired {}

pub(crate) fn warning_required(reasons: Vec<String>) -> Error {
    Error::wrap(Code::DatabaseWarningRequired, "the connection is prod and the statement writes", WarningRequired { reasons })
}

/// Extracts `warning_reasons` from a `database.warning_required` error.
pub fn warning_reasons_of(err: &Error) -> Option<&[String]> {
    err.source()?.downcast_ref::<WarningRequired>().map(|w| w.reasons.as_slice())
}

/// Marker attached to errors that the host maps to RPC `unimplemented`.
#[derive(Debug)]
struct SessionUnimplemented;

impl fmt::Display for SessionUnimplemented {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not yet implemented")
    }
}

impl StdError for SessionUnimplemented {}

pub(crate) fn session_unimplemented(message: &'static str) -> Error {
    Error::wrap(Code::FailedPrecondition, message, SessionUnimplemented)
}

/// Returns true when `err` should be answered as RPC `unimplemented`.
pub fn is_session_unimplemented(err: &Error) -> bool {
    err.source().is_some_and(|src| src.is::<SessionUnimplemented>())
}

/// Returned by `Database::open_session`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub session_id: String,
    pub connection_id: String,
}

/// Input to `Database::run_query`. `Debug` omits `sql` (Rule 9).
pub struct RunInput {
    pub session_id: String,
    pub workspace_id: String,
    pub sql: String,
    pub page_rows: usize,
    pub acknowledged_warning: bool,
}

impl fmt::Debug for RunInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunInput")
            .field("session_id", &self.session_id)
            .field("page_rows", &self.page_rows)
            .field("acknowledged_warning", &self.acknowledged_warning)
            .field("sql_len", &self.sql.len())
            .finish()
    }
}

/// Outcome of one statement in a `RunQuery` run.
#[derive(Clone, Debug)]
pub struct QueryResult {
    pub index: u32,
    pub kind: Kind,
    pub start_offset: u32,
    pub end_offset: u32,
    pub warnings: Vec<String>,
    pub columns: Vec<ResultColumn>,
    pub rows: Vec<Vec<DbValue>>,
    pub has_more: bool,
    pub cut: bool,
    pub rows_affected: i64,
    pub has_rows_affected: bool,
    pub duration_ms: i64,
    pub notices: Vec<String>,
    pub error: Option<StatementError>,
}

/// Outcome of a `RunQuery` call.
#[derive(Clone, Debug)]
pub struct RunOutput {
    pub query_id: String,
    pub results: Vec<QueryResult>,
}

pub(crate) enum SessionCmd {
    RunQuery {
        conn: Box<Connection>,
        page_rows: usize,
        acknowledged_warning: bool,
        sql: String,
        caller_cancel: CancellationToken,
        reply: oneshot::Sender<Result<RunOutput, Error>>,
    },
    CancelQuery {
        reply: oneshot::Sender<Result<bool, Error>>,
    },
    Close {
        ack: Option<oneshot::Sender<()>>,
    },
}

#[derive(Clone)]
pub(crate) struct SessionHandle {
    pub(crate) conn_id: String,
    pub(crate) workspace_id: String,
    pub(crate) tx: mpsc::UnboundedSender<SessionCmd>,
}

struct OpeningSlot {
    id: u64,
    cancel: CancellationToken,
}

struct SessionsSync {
    closed: bool,
    epoch: u64,
    next_open_id: u64,
    epoch_cancel: CancellationToken,
    by_id: HashMap<String, SessionHandle>,
    per_conn: HashMap<String, usize>,
    opening: HashMap<String, Vec<OpeningSlot>>,
}

/// Tracks every open and opening session for a [`crate::Database`].
pub(crate) struct Sessions {
    root_cancel: CancellationToken,
    pub(crate) tasks: TaskTracker,
    sync: Mutex<SessionsSync>,
    #[cfg(test)]
    between_stmt_hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(test)]
    pub(crate) cancel_enqueued: tokio::sync::Notify,
}

pub(crate) struct OpenReservation {
    sessions: Arc<Sessions>,
    conn_id: String,
    epoch: u64,
    open_id: u64,
    pub(crate) cancel: CancellationToken,
    _task_token: TaskTrackerToken,
    committed: bool,
}

impl Drop for OpenReservation {
    fn drop(&mut self) {
        if !self.committed {
            let mut sync = self.sessions.sync.lock().unwrap_or_else(PoisonError::into_inner);
            if sync.epoch == self.epoch {
                remove_opening(&mut sync, &self.conn_id, self.open_id);
                dec_per_conn(&mut sync, &self.conn_id);
            }
        }
    }
}

impl Sessions {
    pub(crate) fn new() -> Arc<Self> {
        let root_cancel = CancellationToken::new();
        let epoch_cancel = root_cancel.child_token();
        Arc::new(Self {
            root_cancel,
            tasks: TaskTracker::new(),
            sync: Mutex::new(SessionsSync {
                closed: false,
                epoch: 1,
                next_open_id: 1,
                epoch_cancel,
                by_id: HashMap::new(),
                per_conn: HashMap::new(),
                opening: HashMap::new(),
            }),
            #[cfg(test)]
            between_stmt_hook: Mutex::new(None),
            #[cfg(test)]
            cancel_enqueued: tokio::sync::Notify::new(),
        })
    }

    /// Reserves a slot against `MAX_SESSIONS_PER_CONNECTION` while opening a session (Rule 10).
    pub(crate) fn reserve(self: &Arc<Self>, conn_id: &str) -> Result<OpenReservation, Error> {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        if sync.closed {
            return Err(Error::new(Code::Unavailable, "the database service is closed"));
        }
        let count = sync.per_conn.get(conn_id).copied().unwrap_or(0);
        if count >= MAX_SESSIONS_PER_CONNECTION {
            return Err(Error::new(Code::DatabaseSessionLimit, "the connection has too many open sessions"));
        }
        let (epoch, open_id) = (sync.epoch, sync.next_open_id);
        sync.next_open_id = sync.next_open_id.wrapping_add(1);
        let cancel = sync.epoch_cancel.child_token();
        sync.per_conn.insert(conn_id.to_owned(), count + 1);
        sync.opening.entry(conn_id.to_owned()).or_default().push(OpeningSlot { id: open_id, cancel: cancel.clone() });
        Ok(OpenReservation {
            sessions: Arc::clone(self),
            conn_id: conn_id.to_owned(),
            epoch,
            open_id,
            cancel,
            _task_token: self.tasks.token(),
            committed: false,
        })
    }

    /// Registers a live session handle once its dedicated connection is open and verified.
    pub(crate) fn commit_open(&self, mut res: OpenReservation, session_id: String, handle: SessionHandle) -> bool {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        let same_epoch = sync.epoch == res.epoch;
        if same_epoch {
            remove_opening(&mut sync, &res.conn_id, res.open_id);
        }
        if sync.closed || !same_epoch || res.cancel.is_cancelled() {
            if same_epoch {
                dec_per_conn(&mut sync, &res.conn_id);
            }
            res.committed = true;
            return false;
        }
        sync.by_id.insert(session_id, handle);
        res.committed = true;
        true
    }

    /// Releases a live session entry when its actor task exits.
    pub(crate) fn finish_session(&self, session_id: &str, conn_id: &str) {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        if sync.by_id.remove(session_id).is_some() {
            dec_per_conn(&mut sync, conn_id);
        }
    }

    pub(crate) fn get(&self, session_id: &str) -> Option<SessionHandle> {
        self.sync.lock().unwrap_or_else(PoisonError::into_inner).by_id.get(session_id).cloned()
    }

    /// Cancels all opening and live sessions for `conn_id` without blocking (safe under `writes`).
    pub(crate) fn close_conn(&self, conn_id: &str) {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(opening) = sync.opening.remove(conn_id) {
            for slot in opening {
                slot.cancel.cancel();
            }
        }
        let ids: Vec<String> = sync.by_id.iter().filter(|(_, h)| h.conn_id == conn_id).map(|(k, _)| k.clone()).collect();
        for id in ids {
            if let Some(handle) = sync.by_id.remove(&id) {
                dec_per_conn(&mut sync, conn_id);
                let _ = handle.tx.send(SessionCmd::Close { ack: None });
            }
        }
    }

    /// Called synchronously from the vault lock guard (zero I/O, never blocks).
    pub(crate) fn on_vault_lock(&self) {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        sync.epoch = sync.epoch.wrapping_add(1);
        sync.epoch_cancel.cancel();
        sync.epoch_cancel = self.root_cancel.child_token();
        for slots in sync.opening.values() {
            for slot in slots {
                slot.cancel.cancel();
            }
        }
        sync.opening.clear();
        let handles: Vec<SessionHandle> = sync.by_id.drain().map(|(_, h)| h).collect();
        sync.per_conn.clear();
        for handle in handles {
            let _ = handle.tx.send(SessionCmd::Close { ack: None });
        }
    }

    fn drain_closed(&self) -> Vec<SessionHandle> {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        sync.closed = true;
        sync.epoch = sync.epoch.wrapping_add(1);
        sync.epoch_cancel.cancel();
        sync.opening.clear();
        sync.per_conn.clear();
        sync.by_id.drain().map(|(_, h)| h).collect()
    }

    /// Stops all sessions, waits for every session task (and any in-flight open) to exit.
    pub(crate) async fn stop(&self) {
        self.abort();
        self.tasks.close();
        self.tasks.wait().await;
    }

    /// Synchronous cancellation for `Drop for Database`.
    pub(crate) fn abort(&self) {
        let handles = self.drain_closed();
        self.root_cancel.cancel();
        for handle in handles {
            let _ = handle.tx.send(SessionCmd::Close { ack: None });
        }
    }

    #[cfg(test)]
    pub(crate) fn live_count(&self) -> usize {
        self.sync.lock().unwrap_or_else(PoisonError::into_inner).by_id.len()
    }

    #[cfg(test)]
    pub(crate) fn set_between_stmt_hook(&self, hook: impl FnOnce() + Send + 'static) {
        *self.between_stmt_hook.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(hook));
    }

    #[cfg(test)]
    pub(crate) fn take_between_stmt_hook(&self) -> Option<Box<dyn FnOnce() + Send>> {
        self.between_stmt_hook.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

fn remove_opening(sync: &mut SessionsSync, conn_id: &str, open_id: u64) {
    let empty = if let Some(list) = sync.opening.get_mut(conn_id) {
        list.retain(|s| s.id != open_id);
        list.is_empty()
    } else {
        false
    };
    if empty {
        sync.opening.remove(conn_id);
    }
}

fn dec_per_conn(sync: &mut SessionsSync, conn_id: &str) {
    if let Some(count) = sync.per_conn.get_mut(conn_id) {
        if *count <= 1 {
            sync.per_conn.remove(conn_id);
        } else {
            *count -= 1;
        }
    }
}

pub(crate) fn session_not_found() -> Error {
    Error::new(Code::DatabaseSessionNotFound, "the session does not exist")
}
