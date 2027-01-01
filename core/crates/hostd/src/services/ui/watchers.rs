//! The windows that watch. One event goes to one of them, the newest of its workspace, so that a
//! screen never opens twice. Nothing is kept for a window that comes later.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_proto::generated::fugue::uiactions::v1 as pb;
use fugue_uiactions::{Delivery, WORKSPACE_LIMIT};
use tokio::sync::Notify;

/// What may wait for a window that does not read: as many events as a workspace may make in one
/// window of the rate limit, which outlasts the life of an event.
const WAITING_MAX: usize = WORKSPACE_LIMIT;

#[derive(Default)]
pub(super) struct Watchers(Mutex<Open>);

#[derive(Default)]
struct Open {
    next: u64,
    /// The newest is last.
    watchers: Vec<Watcher>,
}

struct Watcher {
    id: u64,
    workspace: String,
    screens: HashSet<String>,
    waiting: VecDeque<pb::WatchResponse>,
    wake: Arc<Notify>,
}

/// One watching window, gone when dropped.
pub(super) struct Watch {
    watchers: Arc<Watchers>,
    id: u64,
    wake: Arc<Notify>,
}

impl Watchers {
    fn open(&self) -> MutexGuard<'_, Open> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn watch(self: &Arc<Self>, workspace: String, screens: HashSet<String>) -> Watch {
        let wake = Arc::new(Notify::new());
        let mut open = self.open();
        open.next += 1;
        let id = open.next;
        open.watchers.push(Watcher { id, workspace, screens, waiting: VecDeque::new(), wake: Arc::clone(&wake) });
        Watch { watchers: Arc::clone(self), id, wake }
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.open().watchers.len()
    }

    /// Queues the event for the newest window of the workspace, if that one can draw `screen`.
    pub(super) fn offer(&self, workspace: &str, screen: &str, event: pb::WatchResponse) -> Delivery {
        let mut open = self.open();
        let Some(newest) = open.watchers.iter_mut().rev().find(|watcher| watcher.workspace == workspace) else {
            return Delivery::NoWindow;
        };
        if !newest.screens.contains(screen) {
            return Delivery::NotSupported;
        }
        if newest.waiting.len() >= WAITING_MAX {
            newest.waiting.pop_front();
        }
        newest.waiting.push_back(event);
        newest.wake.notify_one();
        Delivery::Delivered
    }

    /// Drops every event that waits. It only takes a lock: a vault guard may call it.
    pub(super) fn forget(&self) {
        for watcher in &mut self.open().watchers {
            watcher.waiting.clear();
        }
    }

    pub(super) fn take(&self, id: u64) -> Option<pb::WatchResponse> {
        self.open().watchers.iter_mut().find(|watcher| watcher.id == id)?.waiting.pop_front()
    }
}

impl Watch {
    #[cfg(test)]
    pub(super) fn id(&self) -> u64 {
        self.id
    }

    pub(super) async fn next(&self) -> pb::WatchResponse {
        loop {
            if let Some(event) = self.watchers.take(self.id) {
                return event;
            }
            // A wake-up sent since the look above is kept for this wait.
            self.wake.notified().await;
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.watchers.open().watchers.retain(|watcher| watcher.id != self.id);
    }
}
