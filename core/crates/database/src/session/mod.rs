//! Query session manager, public types, and constants (DB-11 to DB-15, Rules 1–11).
//!
//! Each session owns one dedicated connection inside its own task (`actor.rs`). A request never
//! owns the socket, so a dropped request future cannot leave the protocol half-read.

mod actor;
mod api;
pub(crate) mod browse;
pub(crate) mod cells;
mod control;
pub(crate) mod count;
mod cursor;
mod cursor_batch;
mod export;
mod export_ro;
mod run;
mod run_stmt;
mod tx;
mod types;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use tokio_util::task::task_tracker::TaskTrackerToken;
use tokio_util::task::TaskTracker;

use crate::model::Connection;
pub use browse::{BrowseInput, BrowseOutput, FkJump, BROWSE_ROW_CAP, MAX_FILTER_BYTES};
use cells::{CellBudget, CellStore};
pub use cells::{MAX_FETCH_CELL_BYTES, MAX_SERVICE_CELL_BYTES, MAX_SESSION_CELL_BYTES};
pub(crate) use count::Counts;
pub use count::{CountInput, CountOutput, MAX_COUNTS_PER_CONNECTION};
pub use types::*;

const TX_OPEN: u8 = 1;
const TX_FAILED: u8 = 2;
const TX_RUNNING: u8 = 4;

/// Lock-free snapshot of a session's transaction state for `TransactionState` (Rule 8).
pub(crate) struct TxAtomic(AtomicU8);

impl TxAtomic {
    pub(crate) fn new(tx_status: u8) -> Arc<Self> {
        Arc::new(Self(AtomicU8::new(tx_bits(tx_status))))
    }

    pub(crate) fn update_status(&self, tx_status: u8) {
        let bits = tx_bits(tx_status);
        let _ = self.0.try_update(Ordering::Release, Ordering::Acquire, |cur| Some((cur & TX_RUNNING) | bits));
    }

    pub(crate) fn set_running(&self, running: bool) {
        if running {
            self.0.fetch_or(TX_RUNNING, Ordering::Release);
        } else {
            self.0.fetch_and(!TX_RUNNING, Ordering::Release);
        }
    }

    pub(crate) fn snapshot(&self) -> TxState {
        let v = self.0.load(Ordering::Acquire);
        TxState { open: (v & TX_OPEN) != 0, failed: (v & TX_FAILED) != 0, running: (v & TX_RUNNING) != 0 }
    }
}

fn tx_bits(tx_status: u8) -> u8 {
    match tx_status {
        b'T' => TX_OPEN,
        b'E' => TX_OPEN | TX_FAILED,
        _ => 0,
    }
}

/// Optional browse-only execution overrides carried inside [`SessionCmd::RunQuery`].
#[derive(Default)]
pub(crate) struct RunExtra {
    pub(crate) require_trusted: bool,
    pub(crate) params: Vec<String>,
    pub(crate) history_sql: Option<String>,
}

pub(crate) enum SessionCmd {
    RunQuery {
        conn: Box<Connection>,
        page_rows: usize,
        acknowledged_warning: bool,
        sql: String,
        extra: RunExtra,
        caller_cancel: CancellationToken,
        reply: oneshot::Sender<Result<RunOutput, Error>>,
    },
    FetchPage {
        query_id: String,
        page_rows: usize,
        caller_cancel: CancellationToken,
        reply: oneshot::Sender<Result<QueryResult, Error>>,
    },
    ExportResult {
        format: crate::export::ExportFormat,
        omit_header: bool,
        sql: String,
        table: Vec<String>,
        target: crate::export::ExportTarget,
        overwrite: bool,
        caller_cancel: CancellationToken,
        reply: oneshot::Sender<Result<crate::export::ExportOutput, Error>>,
    },
    Commit {
        reply: oneshot::Sender<Result<TxState, Error>>,
    },
    Rollback {
        reply: oneshot::Sender<Result<TxState, Error>>,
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
    pub(crate) database: String,
    pub(crate) tx: mpsc::UnboundedSender<SessionCmd>,
    pub(crate) cells: Arc<Mutex<CellStore>>,
    pub(crate) tx_state: Arc<TxAtomic>,
    pub(crate) session_cancel: CancellationToken,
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
    pub(crate) cell_budget: Arc<CellBudget>,
    sync: Mutex<SessionsSync>,
    #[cfg(test)]
    between_stmt_hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(test)]
    pub(crate) cancel_enqueued: tokio::sync::Notify,
    #[cfg(test)]
    pub(crate) cmd_held: tokio::sync::Notify,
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
            cell_budget: CellBudget::new(MAX_SERVICE_CELL_BYTES),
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
            #[cfg(test)]
            cmd_held: tokio::sync::Notify::new(),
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
        let removed = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            let r = sync.by_id.remove(session_id);
            if r.is_some() {
                dec_per_conn(&mut sync, conn_id);
            }
            r
        };
        if let Some(handle) = removed {
            handle.session_cancel.cancel();
            handle.cells.lock().unwrap_or_else(PoisonError::into_inner).clear();
        }
    }

    pub(crate) fn get(&self, session_id: &str) -> Option<SessionHandle> {
        self.sync.lock().unwrap_or_else(PoisonError::into_inner).by_id.get(session_id).cloned()
    }

    /// Cancels all opening and live sessions for `conn_id` without blocking (safe under `writes`).
    pub(crate) fn close_conn(&self, conn_id: &str) {
        let handles: Vec<SessionHandle> = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(opening) = sync.opening.remove(conn_id) {
                for slot in opening {
                    slot.cancel.cancel();
                }
            }
            let ids: Vec<String> = sync.by_id.iter().filter(|(_, h)| h.conn_id == conn_id).map(|(k, _)| k.clone()).collect();
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                if let Some(handle) = sync.by_id.remove(&id) {
                    dec_per_conn(&mut sync, conn_id);
                    out.push(handle);
                }
            }
            out
        };
        for handle in handles {
            handle.session_cancel.cancel();
            handle.cells.lock().unwrap_or_else(PoisonError::into_inner).clear();
            let _ = handle.tx.send(SessionCmd::Close { ack: None });
        }
    }

    /// Called synchronously from the vault lock guard (zero I/O, never blocks).
    pub(crate) fn on_vault_lock(&self) {
        let handles: Vec<SessionHandle> = {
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
            let out: Vec<SessionHandle> = sync.by_id.drain().map(|(_, h)| h).collect();
            sync.per_conn.clear();
            out
        };
        for handle in handles {
            handle.session_cancel.cancel();
            handle.cells.lock().unwrap_or_else(PoisonError::into_inner).clear();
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
            handle.session_cancel.cancel();
            handle.cells.lock().unwrap_or_else(PoisonError::into_inner).clear();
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
