//! A step of a fake that a test can hold.

use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Notify;

/// A step a test can hold: `entered` says the fake reached it, `release` lets it go on.
#[derive(Default)]
pub(super) struct Gate {
    held: AtomicBool,
    pub(super) entered: Notify,
    release: Notify,
}

impl Gate {
    pub(super) fn hold(&self) {
        self.held.store(true, Ordering::SeqCst);
    }

    /// Later arrivals pass; whoever is held stays so until `release`.
    pub(super) fn let_others_by(&self) {
        self.held.store(false, Ordering::SeqCst);
    }

    pub(super) fn release(&self) {
        self.held.store(false, Ordering::SeqCst);
        self.release.notify_one();
    }

    pub(super) async fn pass(&self) {
        if self.held.load(Ordering::SeqCst) {
            self.entered.notify_one();
            self.release.notified().await;
        }
    }
}
