//! Session ownership state, bounded FIFO set of closed host connection ids, and ownership
//! lifecycle methods on [`Sessions`] (FUG-313).

use std::collections::{HashSet, VecDeque};
use std::sync::PoisonError;
use std::time::SystemTime;

use tokio_util::sync::CancellationToken;

use crate::session::registry::{cancel_and_close, remove_entry};
use crate::session::{SessionCmd, SessionHandle, Sessions, SESSION_ORPHAN_GRACE};

pub(crate) enum SessionOwner {
    Unowned,
    Connected(String),
    Orphaned { deadline: SystemTime },
}

pub(crate) struct SessionEntry {
    pub(crate) handle: SessionHandle,
    pub(crate) owner: SessionOwner,
}

pub(crate) struct OpeningSlot {
    pub(crate) id: u64,
    pub(crate) owner: String,
    pub(crate) cancel: CancellationToken,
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
    /// Returns the session's `conn_id` only if `session_id` is currently orphaned inside its grace
    /// period for `workspace_id` and `caller` is not closed (expiring it if past deadline).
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
            match entry.owner {
                SessionOwner::Orphaned { deadline } if now < deadline => return Some(entry.handle.conn_id.clone()),
                SessionOwner::Orphaned { .. } => remove_entry(&mut sync, session_id),
                SessionOwner::Connected(_) | SessionOwner::Unowned => return None,
            }
        };
        if let Some(handle) = expired {
            cancel_and_close(handle);
        }
        None
    }

    /// Reclaims an orphaned session inside its grace period. Does not move ownership from a live
    /// owner or an unowned session, and refuses closed callers.
    pub(crate) fn reclaim(&self, session_id: &str, workspace_id: &str, caller: &str, now: SystemTime) -> bool {
        if caller.is_empty() {
            return false;
        }
        let (reclaimed, expired) = {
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
            match entry.owner {
                SessionOwner::Orphaned { deadline } if now >= deadline => (false, remove_entry(&mut sync, session_id)),
                SessionOwner::Orphaned { .. } => {
                    entry.owner = SessionOwner::Connected(caller.to_owned());
                    (true, None)
                }
                SessionOwner::Connected(_) | SessionOwner::Unowned => (false, None),
            }
        };
        if let Some(handle) = expired {
            cancel_and_close(handle);
        }
        reclaimed
    }

    /// Returns the orphan grace deadline for `session_id` while it is disconnected.
    pub(crate) fn orphan_deadline(&self, session_id: &str) -> Option<SystemTime> {
        let sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        match sync.by_id.get(session_id)?.owner {
            SessionOwner::Orphaned { deadline } => Some(deadline),
            SessionOwner::Connected(_) | SessionOwner::Unowned => None,
        }
    }

    /// Marks sessions owned by `owner` as orphaned for [`SESSION_ORPHAN_GRACE`], cancels opening
    /// sessions for `owner`, records `owner` closed, and enqueues `Orphan` under the lock so it
    /// cannot race past a later reclaim.
    pub(crate) fn on_owner_closed(&self, owner: &str, now: SystemTime) {
        if owner.is_empty() {
            return;
        }
        let cancels: Vec<CancellationToken> = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            sync.closed_owners.insert(owner);
            for slots in sync.opening.values() {
                for slot in slots {
                    if slot.owner == owner {
                        slot.cancel.cancel();
                    }
                }
            }
            let deadline = now + SESSION_ORPHAN_GRACE;
            let mut out = Vec::new();
            for entry in sync.by_id.values_mut() {
                if matches!(&entry.owner, SessionOwner::Connected(o) if o == owner) {
                    entry.owner = SessionOwner::Orphaned { deadline };
                    let next_cancel = entry.handle.session_cancel.child_token();
                    out.push(std::mem::replace(&mut entry.handle.owner_cancel, next_cancel));
                    let _ = entry.handle.tx.send(SessionCmd::Orphan);
                }
            }
            out
        };
        for old_cancel in cancels {
            old_cancel.cancel();
        }
    }
}
