//! A close asked while a resume of the session is under way finds no run to stop. It is noted
//! for the resumes under way, which then start nothing and keep nothing. A note lives as long as
//! they do.

use std::sync::Arc;

use super::{Registry, VendorSessions};

/// The resumes of one session under way, and the closes asked since the first of them began.
#[derive(Default)]
pub(super) struct Asked {
    resumes: usize,
    closes: u64,
}

/// One resume under way: taken before it reads the record of its session.
pub(super) struct Resuming {
    service: Arc<VendorSessions>,
    session: String,
    seen: u64,
}

impl VendorSessions {
    pub(super) fn resuming(self: &Arc<Self>, session: &str) -> Resuming {
        let seen = {
            let mut registry = self.registry();
            let asked = registry.resuming.entry(session.to_owned()).or_default();
            asked.resumes += 1;
            asked.closes
        };
        Resuming { service: Arc::clone(self), session: session.to_owned(), seen }
    }

    /// Tells the resumes of `session` under way that it is closed.
    pub(super) fn note_close(&self, session: &str) {
        if let Some(asked) = self.registry().resuming.get_mut(session) {
            asked.closes += 1;
        }
    }
}

impl Resuming {
    /// Whether the session was closed since this resume began, read under the caller's lock.
    pub(super) fn closed(&self, registry: &Registry) -> bool {
        registry.resuming.get(&self.session).is_some_and(|asked| asked.closes != self.seen)
    }
}

/// Takes the lock of the registry: never dropped while it is held.
impl Drop for Resuming {
    fn drop(&mut self) {
        let mut registry = self.service.registry();
        if let Some(asked) = registry.resuming.get_mut(&self.session) {
            asked.resumes -= 1;
            if asked.resumes == 0 {
                registry.resuming.remove(&self.session);
            }
        }
    }
}
