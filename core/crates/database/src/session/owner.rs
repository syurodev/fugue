//! Session ownership state, bounded FIFO set of closed host connection ids, and ownership
//! lifecycle methods on [`Sessions`] (FUG-313).

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use tokio_util::sync::CancellationToken;

use crate::session::registry::{cancel_and_close, remove_entry};
use crate::session::{SessionCmd, SessionHandle, Sessions, SESSION_IDLE_TIMEOUT, SESSION_ORPHAN_GRACE, SESSION_ORPHAN_POLL};

pub(crate) enum SessionOwner {
    Unowned,
    Connected(String),
    Orphaned { gen: u64, orphaned_at: SystemTime, timer_cancel: CancellationToken },
}

pub(crate) struct SessionEntry {
    pub(crate) handle: SessionHandle,
    pub(crate) owner: SessionOwner,
    pub(crate) committing: bool,
}

pub(crate) struct OpeningSlot {
    pub(crate) id: u64,
    pub(crate) owner: String,
    pub(crate) cancel: CancellationToken,
}

/// Single expiry rule used by every lookup, reclaim, actor check, and orphan timer.
pub(super) fn orphan_expiry(orphaned_at: SystemTime, committing: bool) -> SystemTime {
    if committing {
        orphaned_at + SESSION_IDLE_TIMEOUT
    } else {
        orphaned_at + SESSION_ORPHAN_GRACE
    }
}

pub(super) fn is_expired(entry: &SessionEntry, now: SystemTime) -> bool {
    match entry.owner {
        SessionOwner::Orphaned { orphaned_at, .. } => now >= orphan_expiry(orphaned_at, entry.committing),
        SessionOwner::Connected(_) | SessionOwner::Unowned => false,
    }
}

/// Marks a session as executing a commit so disconnect and the 30s grace deadline do not cancel
/// it; the 30-minute [`SESSION_IDLE_TIMEOUT`] cap still applies.
pub(super) struct CommitGuard {
    sessions: Arc<Sessions>,
    session_id: String,
}

impl CommitGuard {
    pub(super) fn enter(sessions: &Arc<Sessions>, session_id: &str) -> Self {
        {
            let mut sync = sessions.sync.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = sync.by_id.get_mut(session_id) {
                entry.committing = true;
            }
        }
        Self { sessions: Arc::clone(sessions), session_id: session_id.to_owned() }
    }
}

impl Drop for CommitGuard {
    fn drop(&mut self) {
        let mut sync = self.sessions.sync.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = sync.by_id.get_mut(&self.session_id) {
            entry.committing = false;
        }
    }
}

/// Maximum number of recently closed host connection ids retained per registry/grant table.
pub(crate) const MAX_CLOSED_OWNERS: usize = 4096;

#[derive(Default)]
pub(crate) struct ClosedOwners {
    order: VecDeque<String>,
    set: HashSet<String>,
}

impl ClosedOwners {
    /// Records `owner` as closed, evicting the oldest entry if the bound is reached.
    pub(crate) fn insert(&mut self, owner: &str) {
        if owner.is_empty() || self.set.contains(owner) {
            return;
        }
        if self.order.len() >= MAX_CLOSED_OWNERS {
            if let Some(oldest) = self.order.pop_front() {
                self.set.remove(&oldest);
            }
        }
        let owned = owner.to_owned();
        self.set.insert(owned.clone());
        self.order.push_back(owned);
    }

    pub(crate) fn contains(&self, owner: &str) -> bool {
        !owner.is_empty() && self.set.contains(owner)
    }
}

impl Sessions {
    /// Returns the session's `conn_id` only if `session_id` is currently orphaned and unexpired
    /// for `workspace_id` and `caller` is not closed (expiring it if past deadline).
    pub(crate) fn orphaned_conn_id(&self, session_id: &str, workspace_id: &str, caller: &str, now: SystemTime) -> Option<String> {
        if caller.is_empty() {
            return None;
        }
        let expired = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            if sync.closed_owners.contains(caller) {
                return None;
            }
            let entry = sync.by_id.get(session_id)?;
            if entry.handle.workspace_id != workspace_id {
                return None;
            }
            if is_expired(entry, now) {
                remove_entry(&mut sync, session_id)
            } else if matches!(entry.owner, SessionOwner::Orphaned { .. }) {
                return Some(entry.handle.conn_id.clone());
            } else {
                return None;
            }
        };
        if let Some(handle) = expired {
            cancel_and_close(handle);
        }
        None
    }

    /// Reclaims an orphaned session inside its effective expiry deadline. Does not move ownership
    /// from a live owner or an unowned session, and refuses closed callers.
    pub(crate) fn reclaim(&self, session_id: &str, workspace_id: &str, caller: &str, now: SystemTime) -> bool {
        if caller.is_empty() {
            return false;
        }
        let (reclaimed, expired, old_timer) = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            if sync.closed_owners.contains(caller) {
                return false;
            }
            let Some(entry) = sync.by_id.get_mut(session_id) else {
                return false;
            };
            if entry.handle.workspace_id != workspace_id {
                return false;
            }
            if is_expired(entry, now) {
                (false, remove_entry(&mut sync, session_id), None)
            } else if matches!(entry.owner, SessionOwner::Orphaned { .. }) {
                let prev = std::mem::replace(&mut entry.owner, SessionOwner::Connected(caller.to_owned()));
                let timer = match prev {
                    SessionOwner::Orphaned { timer_cancel, .. } => Some(timer_cancel),
                    SessionOwner::Connected(_) | SessionOwner::Unowned => None,
                };
                (true, None, timer)
            } else {
                (false, None, None)
            }
        };
        if let Some(timer) = old_timer {
            timer.cancel();
        }
        if let Some(handle) = expired {
            cancel_and_close(handle);
        }
        reclaimed
    }

    /// Returns the effective orphan expiry deadline for `session_id` while it is disconnected.
    pub(crate) fn orphan_deadline(&self, session_id: &str) -> Option<SystemTime> {
        let sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = sync.by_id.get(session_id)?;
        match entry.owner {
            SessionOwner::Orphaned { orphaned_at, .. } => Some(orphan_expiry(orphaned_at, entry.committing)),
            SessionOwner::Connected(_) | SessionOwner::Unowned => None,
        }
    }

    /// Marks sessions owned by `owner` as orphaned, cancels opening sessions for `owner`, records
    /// `owner` closed, enqueues `Orphan` under the lock, and spawns one non-blocking grace timer
    /// task per orphaned session on `self.tasks`.
    pub(crate) fn on_owner_closed(self: &Arc<Self>, owner: &str, clock: &Arc<dyn Clock>) {
        if owner.is_empty() {
            return;
        }
        let now = clock.now();
        let (cancels, timers) = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            sync.closed_owners.insert(owner);
            for slots in sync.opening.values() {
                for slot in slots {
                    if slot.owner == owner {
                        slot.cancel.cancel();
                    }
                }
            }
            let mut cancels = Vec::new();
            let mut timers = Vec::new();
            let mut next_gen = sync.next_orphan_gen;
            for (session_id, entry) in sync.by_id.iter_mut() {
                if matches!(&entry.owner, SessionOwner::Connected(o) if o == owner) {
                    next_gen = next_gen.wrapping_add(1);
                    let timer_cancel = entry.handle.session_cancel.child_token();
                    entry.owner = SessionOwner::Orphaned { gen: next_gen, orphaned_at: now, timer_cancel: timer_cancel.clone() };
                    let next_cancel = entry.handle.session_cancel.child_token();
                    cancels.push(std::mem::replace(&mut entry.handle.owner_cancel, next_cancel));
                    let _ = entry.handle.tx.send(SessionCmd::Orphan);
                    timers.push((session_id.clone(), next_gen, timer_cancel));
                }
            }
            sync.next_orphan_gen = next_gen;
            (cancels, timers)
        };
        for old_cancel in cancels {
            old_cancel.cancel();
        }
        for (session_id, gen, timer_cancel) in timers {
            if !timer_cancel.is_cancelled() {
                self.tasks.spawn(run_orphan_timer(Arc::clone(self), Arc::clone(clock), session_id, gen, timer_cancel));
            }
        }
    }

    fn poll_orphan_timer(&self, session_id: &str, gen: u64, now: SystemTime) -> Option<Duration> {
        let expired = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            let entry = sync.by_id.get(session_id)?;
            let SessionOwner::Orphaned { gen: cur_gen, orphaned_at, .. } = entry.owner else {
                return None;
            };
            if cur_gen != gen {
                return None;
            }
            if is_expired(entry, now) {
                remove_entry(&mut sync, session_id)
            } else {
                let deadline = orphan_expiry(orphaned_at, entry.committing);
                return Some(deadline.duration_since(now).unwrap_or_default().min(SESSION_ORPHAN_POLL));
            }
        };
        if let Some(handle) = expired {
            cancel_and_close(handle);
        }
        None
    }
}

async fn run_orphan_timer(sessions: Arc<Sessions>, clock: Arc<dyn Clock>, session_id: String, gen: u64, timer_cancel: CancellationToken) {
    loop {
        let Some(wait) = sessions.poll_orphan_timer(&session_id, gen, clock.now()) else {
            return;
        };
        tokio::select! {
            () = timer_cancel.cancelled() => return,
            () = tokio::time::sleep(wait) => {}
        }
    }
}
