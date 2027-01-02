//! Active connection tests, so a vault lock or service close cancels them all.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio_util::sync::CancellationToken;

struct ActiveTest {
    conn_id: Option<String>,
    token: CancellationToken,
}

#[derive(Default)]
pub(crate) struct RunningTests {
    seq: AtomicU64,
    active: Mutex<HashMap<u64, ActiveTest>>,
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
        self.insert(None, token)
    }

    pub(crate) fn register_for_conn(self: &Arc<Self>, conn_id: &str, token: CancellationToken) -> TestGuard {
        self.insert(Some(conn_id.to_owned()), token)
    }

    fn insert(self: &Arc<Self>, conn_id: Option<String>, token: CancellationToken) -> TestGuard {
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        self.active.lock().unwrap_or_else(PoisonError::into_inner).insert(id, ActiveTest { conn_id, token: token.clone() });
        TestGuard { running: Arc::clone(self), id, token }
    }

    /// Cancels every running test targeting `conn_id`. Called after a save or delete.
    pub(crate) fn cancel_conn(&self, conn_id: &str) {
        let tokens = {
            let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
            let mut tokens = Vec::new();
            active.retain(|_, t| {
                if t.conn_id.as_deref() == Some(conn_id) {
                    tokens.push(t.token.clone());
                    false
                } else {
                    true
                }
            });
            tokens
        };
        for token in tokens {
            token.cancel();
        }
    }

    /// Cancels every running test. Called from the vault lock guard, so it does no I/O.
    pub(crate) fn cancel_all(&self) {
        let tokens: Vec<CancellationToken> =
            self.active.lock().unwrap_or_else(PoisonError::into_inner).drain().map(|(_, t)| t.token).collect();
        for token in tokens {
            token.cancel();
        }
    }
}
