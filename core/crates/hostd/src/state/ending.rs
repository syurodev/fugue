//! What the host does on its way down besides closing its services: what runs first in a drain,
//! and what a forced exit still runs.

use std::sync::PoisonError;

use super::HostState;

impl HostState {
    /// What must still happen when the process ends without closing its services: it runs on the
    /// stop thread, so it may not need the runtime, and it holds up the exit while it runs: no
    /// wait without a short bound (the one of the snapshots waits up to a second for its git
    /// commands). In the order registered.
    pub(crate) fn on_forced_exit(&self, last: impl Fn() + Send + Sync + 'static) {
        self.forced_exit.lock().unwrap_or_else(PoisonError::into_inner).push(Box::new(last));
    }

    /// Called before every exit that skips the close of the services.
    pub(crate) fn before_forced_exit(&self) {
        for last in self.forced_exit.lock().unwrap_or_else(PoisonError::into_inner).iter() {
            last();
        }
    }

    /// What happens first when the drain starts, before the server hears of it and drops its
    /// socket. Run at once when the drain is under way already.
    pub(crate) fn on_drain(&self, first: impl FnOnce() + Send + 'static) {
        let mut registered = self.drain_start.lock().unwrap_or_else(PoisonError::into_inner);
        if self.is_draining() {
            first();
        } else {
            *registered = Some(Box::new(first));
        }
    }

    /// Runs what was registered to be first in the drain, once.
    pub(super) fn start_drain(&self) {
        let first = self.drain_start.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(first) = first {
            first();
        }
    }
}
