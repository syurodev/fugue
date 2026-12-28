//! A bounded queue between the storing path, the tasks of `session_pulls` and the vault's lock
//! guard, which empties it: what waits must be gone when the lock returns, and a channel can only
//! be emptied by its reader.
//!
//! Callers: `session_pulls`.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

struct Waiting<T> {
    items: VecDeque<T>,
    closed: bool,
}

pub(super) struct Queue<T> {
    waiting: Mutex<Waiting<T>>,
    limit: usize,
    /// Told when something was put in or the queue closed; it has one reader.
    added: Notify,
    /// Told when something was taken out; the pass over stored sessions waits on it.
    taken: Notify,
}

impl<T> Queue<T> {
    pub(super) fn new(limit: usize) -> Self {
        let waiting = Mutex::new(Waiting { items: VecDeque::new(), closed: false });
        Self { waiting, limit, added: Notify::new(), taken: Notify::new() }
    }

    fn waiting(&self) -> MutexGuard<'_, Waiting<T>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives `item` back when the queue is full or closed.
    pub(super) fn push(&self, item: T) -> Result<(), T> {
        let mut waiting = self.waiting();
        if waiting.closed || waiting.items.len() >= self.limit {
            return Err(item);
        }
        waiting.items.push_back(item);
        self.added.notify_one();
        Ok(())
    }

    /// The next one; `None` once the queue is closed and empty.
    pub(super) async fn pop(&self) -> Option<T> {
        loop {
            {
                let mut waiting = self.waiting();
                if let Some(item) = waiting.items.pop_front() {
                    self.taken.notify_one();
                    return Some(item);
                }
                if waiting.closed {
                    return None;
                }
            }
            self.added.notified().await;
        }
    }

    /// Waits until less than half of the queue is in use.
    pub(super) async fn room(&self) {
        while self.waiting().items.len() > self.limit / 2 {
            self.taken.notified().await;
        }
    }

    /// Takes out all that waits.
    pub(super) fn clear(&self) -> Vec<T> {
        let cleared = self.waiting().items.drain(..).collect();
        self.taken.notify_one();
        cleared
    }

    pub(super) fn close(&self) {
        self.waiting().closed = true;
        self.added.notify_one();
    }
}
