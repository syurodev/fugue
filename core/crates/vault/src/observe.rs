//! The state-only view of the lifecycle: snapshots, subscriptions and lock guards.

use std::panic::{catch_unwind, AssertUnwindSafe};

use tokio::sync::watch;

use crate::vault::Vault;

/// The vault lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    NotConfigured,
    Locked,
    Unlocked,
}

impl State {
    /// The value the Host API carries.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotConfigured => "not_configured",
            Self::Locked => "locked",
            Self::Unlocked => "unlocked",
        }
    }
}

/// The owner-versioned state. The incarnation changes with every [`Vault`]; the revision grows by
/// one for every state change within it, so a gap between two snapshots means changes were missed.
/// A snapshot never carries a key, a password or a payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub incarnation: String,
    pub revision: u64,
    pub state: State,
}

/// A subscriber's view of the latest snapshot. It only hands out copies, so nothing a subscriber
/// holds can delay a lock.
#[derive(Debug)]
pub struct Subscription(watch::Receiver<Snapshot>);

impl Subscription {
    /// The latest snapshot published. An unlocked one is published only once the key is usable.
    pub fn latest(&self) -> Snapshot {
        self.0.borrow().clone()
    }

    /// Waits for a snapshot published since the subscription began or since this last returned.
    /// The vault keeps only the latest one: a slow subscriber sees a revision gap. `false` once
    /// the vault is gone and nothing is left to see.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// Names a registered lock guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockGuardId(u64);

pub(crate) type Guard = Box<dyn Fn(&Snapshot) + Send + Sync>;

/// The guards in registration order.
#[derive(Default)]
pub(crate) struct Guards {
    last: u64,
    registered: Vec<(u64, Guard)>,
}

impl Guards {
    /// Runs every guard. One that panics does not keep the others, or the caller, from running:
    /// a lock must still reach the point where it wipes the key.
    pub(crate) fn run(&self, snapshot: &Snapshot) {
        for (_, guard) in &self.registered {
            run_one(guard, snapshot);
        }
    }
}

fn run_one(guard: &Guard, snapshot: &Snapshot) {
    // The panic value is dropped unread: it may hold a secret. Its destructor is foreign code
    // too and may panic; what that one throws is leaked, so that nothing unwinds from here.
    if let Err(value) = catch_unwind(AssertUnwindSafe(|| guard(snapshot))) {
        if let Err(again) = catch_unwind(AssertUnwindSafe(|| drop(value))) {
            std::mem::forget(again);
        }
    }
}

impl Vault {
    /// The current snapshot.
    pub fn snapshot(&self) -> Snapshot {
        self.shared.read().snapshot.clone()
    }

    /// Subscribes to the changes from now on.
    pub fn observe(&self) -> Subscription {
        Subscription(self.shared.events.subscribe())
    }

    /// Installs a synchronous guard and calls it at once with the current snapshot. After that it
    /// runs for every state change, in registration order. When the vault locks, the guard gets
    /// the locked snapshot before the data key is wiped, and from then on nothing seals or opens,
    /// so a consumer that drops its cached keys in the guard is done when [`Vault::lock`] returns.
    ///
    /// A guard must be quick, must not block or perform I/O, must not call `lock`, `setup`, an
    /// unlock or the guard methods, and must not own a [`Vault`] clone (a reference cycle).
    pub fn register_lock_guard(&self, guard: impl Fn(&Snapshot) + Send + Sync + 'static) -> LockGuardId {
        let mut lifecycle = self.shared.lifecycle();
        let guard: Guard = Box::new(guard);
        run_one(&guard, &self.snapshot());
        lifecycle.guards.last += 1;
        let id = lifecycle.guards.last;
        lifecycle.guards.registered.push((id, guard));
        LockGuardId(id)
    }

    /// Removes a guard, waiting for a call in flight. Removing it twice does nothing.
    pub fn remove_lock_guard(&self, id: LockGuardId) {
        self.shared.lifecycle().guards.registered.retain(|(registered, _)| *registered != id.0);
    }
}
