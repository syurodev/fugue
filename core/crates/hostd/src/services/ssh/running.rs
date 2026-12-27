//! The `Test` calls that run: a bounded number, each with the configurations it connects with, so
//! that a change of one of them ends it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio_util::sync::CancellationToken;

/// The most tests that run at once. Each holds a connection; the app needs one.
pub(super) const MAX_TESTS: usize = 4;

struct Test {
    /// The configuration tested, and its jump once that is known.
    uses: Vec<String>,
    stop: CancellationToken,
}

#[derive(Default)]
struct Running {
    tests: HashMap<u64, Test>,
    begun: u64,
}

#[derive(Default)]
pub(super) struct Tests(Mutex<Running>);

/// One running test; its place is free again when this is dropped.
pub(super) struct Run {
    tests: Arc<Tests>,
    number: u64,
    stop: CancellationToken,
}

impl Tests {
    fn running(&self) -> MutexGuard<'_, Running> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A place for a test of configuration `id`, or `None` when all are taken.
    pub(super) fn begin(self: &Arc<Self>, id: &str) -> Option<Run> {
        let mut running = self.running();
        if running.tests.len() >= MAX_TESTS {
            return None;
        }
        running.begun += 1;
        let (number, stop) = (running.begun, CancellationToken::new());
        running.tests.insert(number, Test { uses: vec![id.to_owned()], stop: stop.clone() });
        Some(Run { tests: Arc::clone(self), number, stop })
    }

    /// Ends every test that connects with configuration `id`.
    pub(super) fn stop_using(&self, id: &str) {
        for test in self.running().tests.values().filter(|test| test.uses.iter().any(|used| used == id)) {
            test.stop.cancel();
        }
    }
}

impl Run {
    /// The test goes through configuration `jump`. Said before its row is read.
    pub(super) fn through(&self, jump: &str) {
        if let Some(test) = self.tests.running().tests.get_mut(&self.number) {
            test.uses.push(jump.to_owned());
        }
    }

    /// Ready once a change has ended this test.
    pub(super) async fn stopped(&self) {
        self.stop.cancelled().await;
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.tests.running().tests.remove(&self.number);
    }
}
