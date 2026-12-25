//! One fetch of an address at a time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::OwnedMutexGuard;

type Locks = Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>;

#[derive(Default)]
pub(crate) struct Flights {
    locks: Locks,
}

impl Flights {
    /// Waits for the turn of `url`. Dropping the wait or the turn forgets an address nobody else
    /// asks for.
    pub(crate) async fn lock(&self, url: &str) -> Turn {
        let lock = Arc::clone(self.locks.lock().unwrap_or_else(PoisonError::into_inner).entry(url.to_owned()).or_default());
        let mut turn = Turn { locks: Arc::clone(&self.locks), url: url.to_owned(), held: None };
        turn.held = Some(lock.lock_owned().await);
        turn
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.locks.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

pub(crate) struct Turn {
    locks: Locks,
    url: String,
    held: Option<OwnedMutexGuard<()>>,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut locks = self.locks.lock().unwrap_or_else(PoisonError::into_inner);
        self.held = None;
        // The map's own reference is the only one left.
        if locks.get(&self.url).is_some_and(|lock| Arc::strong_count(lock) == 1) {
            locks.remove(&self.url);
        }
    }
}
