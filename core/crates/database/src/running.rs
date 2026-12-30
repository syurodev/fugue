//! Active connection tests, so a vault lock or service close cancels them all.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub(crate) struct RunningTests {
    seq: AtomicU64,
    active: Mutex<HashMap<u64, CancellationToken>>,
}

pub(crate) struct TestGuard {
    running: Arc<RunningTests>,
    id: u64,
    token: CancellationToken,
}

impl TestGuard {
    pub(crate) fn token(&self) -> &CancellationToken {
        &self.token
    }
}

impl Drop for TestGuard {
    fn drop(&mut self) {
        self.running.active.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.id);
    }
}

impl RunningTests {
    pub(crate) fn register(self: &Arc<Self>, token: CancellationToken) -> TestGuard {
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        self.active.lock().unwrap_or_else(PoisonError::into_inner).insert(id, token.clone());
        TestGuard { running: Arc::clone(self), id, token }
    }

    /// Cancels every running test. Called from the vault lock guard, so it does no I/O.
    pub(crate) fn cancel_all(&self) {
        let tokens: Vec<CancellationToken> =
            self.active.lock().unwrap_or_else(PoisonError::into_inner).drain().map(|(_, token)| token).collect();
        for token in tokens {
            token.cancel();
        }
    }
}
