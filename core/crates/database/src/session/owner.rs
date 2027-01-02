//! Session ownership state and bounded FIFO set of closed host connection ids so detached late
//! calls cannot bind or grant resources to a connection that has already closed (FUG-313).

use std::collections::{HashSet, VecDeque};
use std::time::SystemTime;

use tokio_util::sync::CancellationToken;

use crate::session::SessionHandle;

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
