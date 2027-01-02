//! Session registry tracking live and opening sessions, per-connection ownership, and orphan
//! grace deadlines (FUG-313).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};
use tokio_util::sync::CancellationToken;
use tokio_util::task::task_tracker::TaskTrackerToken;
use tokio_util::task::TaskTracker;

use crate::session::cells::CellBudget;
use crate::session::owner::{is_expired, ClosedOwners, OpeningSlot, SessionEntry, SessionOwner};
use crate::session::{SessionCmd, SessionHandle, MAX_SERVICE_CELL_BYTES, MAX_SESSIONS_PER_CONNECTION};

pub(super) struct SessionsSync {
    closed: bool,
    epoch: u64,
    next_open_id: u64,
    pub(super) next_orphan_gen: u64,
    epoch_cancel: CancellationToken,
    pub(super) by_id: HashMap<String, SessionEntry>,
    per_conn: HashMap<String, usize>,
    pub(super) opening: HashMap<String, Vec<OpeningSlot>>,
    pub(super) closed_owners: ClosedOwners,
}

/// Tracks every open and opening session for a [`crate::Database`].
pub(crate) struct Sessions {
    root_cancel: CancellationToken,
    pub(crate) tasks: TaskTracker,
    pub(crate) cell_budget: Arc<CellBudget>,
    pub(super) sync: Mutex<SessionsSync>,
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
                next_orphan_gen: 0,
                epoch_cancel,
                by_id: HashMap::new(),
                per_conn: HashMap::new(),
                opening: HashMap::new(),
                closed_owners: ClosedOwners::default(),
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
    pub(crate) fn reserve(self: &Arc<Self>, conn_id: &str, owner: &str) -> Result<OpenReservation, Error> {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        if sync.closed {
            return Err(Error::new(Code::Unavailable, "the database service is closed"));
        }
        if sync.closed_owners.contains(owner) {
            return Err(Error::new(Code::Unavailable, "the connection is closed"));
        }
        let count = sync.per_conn.get(conn_id).copied().unwrap_or(0);
        if count >= MAX_SESSIONS_PER_CONNECTION {
            return Err(Error::new(Code::DatabaseSessionLimit, "the connection has too many open sessions"));
        }
        let (epoch, open_id) = (sync.epoch, sync.next_open_id);
        sync.next_open_id = sync.next_open_id.wrapping_add(1);
        let cancel = sync.epoch_cancel.child_token();
        sync.per_conn.insert(conn_id.to_owned(), count + 1);
        sync.opening.entry(conn_id.to_owned()).or_default().push(OpeningSlot {
            id: open_id,
            owner: owner.to_owned(),
            cancel: cancel.clone(),
        });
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
    pub(crate) fn commit_open(&self, mut res: OpenReservation, session_id: String, handle: SessionHandle, owner: &str) -> bool {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        let same_epoch = sync.epoch == res.epoch;
        if same_epoch {
            remove_opening(&mut sync, &res.conn_id, res.open_id);
        }
        if sync.closed || !same_epoch || res.cancel.is_cancelled() || sync.closed_owners.contains(owner) {
            if same_epoch {
                dec_per_conn(&mut sync, &res.conn_id);
            }
            res.committed = true;
            return false;
        }
        let owner = if owner.is_empty() { SessionOwner::Unowned } else { SessionOwner::Connected(owner.to_owned()) };
        sync.by_id.insert(session_id, SessionEntry { handle, owner, committing: false });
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
        if let Some(entry) = removed {
            entry.handle.session_cancel.cancel();
            entry.handle.cells.lock().unwrap_or_else(PoisonError::into_inner).clear();
        }
    }

    /// Returns a live session handle, expiring and closing it first if its orphan grace elapsed.
    pub(crate) fn get_live(&self, session_id: &str, now: SystemTime) -> Option<SessionHandle> {
        let expired = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            let entry = sync.by_id.get(session_id)?;
            if is_expired(entry, now) {
                remove_entry(&mut sync, session_id)
            } else {
                return Some(entry.handle.clone());
            }
        };
        if let Some(handle) = expired {
            cancel_and_close(handle);
        }
        None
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
            let ids: Vec<String> = sync.by_id.iter().filter(|(_, e)| e.handle.conn_id == conn_id).map(|(k, _)| k.clone()).collect();
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                if let Some(entry) = sync.by_id.remove(&id) {
                    dec_per_conn(&mut sync, conn_id);
                    out.push(entry.handle);
                }
            }
            out
        };
        for handle in handles {
            cancel_and_close(handle);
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
            let out: Vec<SessionHandle> = sync.by_id.drain().map(|(_, e)| e.handle).collect();
            sync.per_conn.clear();
            out
        };
        for handle in handles {
            cancel_and_close(handle);
        }
    }

    fn drain_closed(&self) -> Vec<SessionHandle> {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        sync.closed = true;
        sync.epoch = sync.epoch.wrapping_add(1);
        sync.epoch_cancel.cancel();
        sync.opening.clear();
        sync.per_conn.clear();
        sync.by_id.drain().map(|(_, e)| e.handle).collect()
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
            cancel_and_close(handle);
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

pub(super) fn cancel_and_close(handle: SessionHandle) {
    handle.session_cancel.cancel();
    handle.cells.lock().unwrap_or_else(PoisonError::into_inner).clear();
    let _ = handle.tx.send(SessionCmd::Close { ack: None });
}

pub(super) fn remove_entry(sync: &mut SessionsSync, session_id: &str) -> Option<SessionHandle> {
    let entry = sync.by_id.remove(session_id)?;
    dec_per_conn(sync, &entry.handle.conn_id);
    Some(entry.handle)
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
