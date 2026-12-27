//! The connections, still locked since a change of them: what has to follow from that change is
//! done with this in hand, before another change can come.

use std::collections::HashMap;
use std::ops::Deref;
use std::sync::MutexGuard;

use fugue_rpc::ConnectionId;

use super::ConnPhase;

pub(super) struct Changed<'a> {
    conns: MutexGuard<'a, HashMap<ConnectionId, ConnPhase>>,
    /// Declared after the lock, so dropped after it.
    #[cfg(test)]
    _after: After,
}

impl<'a> Changed<'a> {
    pub(super) fn new(conns: MutexGuard<'a, HashMap<ConnectionId, ConnPhase>>) -> Self {
        Self {
            conns,
            #[cfg(test)]
            _after: After,
        }
    }
}

impl Deref for Changed<'_> {
    type Target = HashMap<ConnectionId, ConnPhase>;

    fn deref(&self) -> &Self::Target {
        &self.conns
    }
}

#[cfg(test)]
thread_local! {
    /// What a test does the moment this thread gives up the lock of a change, which is the first
    /// moment another change can come.
    pub(super) static AFTER: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
struct After;

#[cfg(test)]
impl Drop for After {
    fn drop(&mut self) {
        if let Some(next) = AFTER.take() {
            next();
        }
    }
}
