//! Purpose: drops the secrets held for a while when their time is up, without waiting for the
//! next call. Nothing wakes while nothing that expires is held.
//! Owner: Database module (FUG-672).
//! Callers: the service.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::clock::Clock;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::memory::Memory;

#[derive(Default)]
pub(crate) struct Purger {
    wake: Arc<Notify>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Purger {
    /// Watches what `memory` holds now. Outside a runtime the next access purges instead.
    pub(crate) fn arm(&self, memory: &Arc<Memory>, clock: &Arc<dyn Clock>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let mut task = self.task.lock().unwrap_or_else(PoisonError::into_inner);
        if task.as_ref().is_none_or(JoinHandle::is_finished) {
            let (memory, clock, wake) = (Arc::clone(memory), Arc::clone(clock), Arc::clone(&self.wake));
            *task = Some(runtime.spawn(run(memory, clock, wake)));
        }
        self.wake.notify_one();
    }

    pub(crate) fn stop(&self) {
        if let Some(task) = self.task.lock().unwrap_or_else(PoisonError::into_inner).take() {
            task.abort();
        }
    }
}

/// The longest one wait lasts: the clock the expiry is read from can be moved meanwhile.
const LOOK_AGAIN: Duration = Duration::from_secs(10);

async fn run(memory: Arc<Memory>, clock: Arc<dyn Clock>, wake: Arc<Notify>) {
    loop {
        // Before the next time is chosen: what a clock moved back has expired goes now.
        memory.purge(clock.as_ref());
        let Some(at) = memory.next_expiry() else {
            wake.notified().await;
            continue;
        };
        // A secret is expired only after its time.
        let wait = at.duration_since(clock.now()).unwrap_or_default() + Duration::from_millis(1);
        tokio::select! {
            () = tokio::time::sleep(wait.min(LOOK_AGAIN)) => {}
            () = wake.notified() => {}
        }
    }
}
