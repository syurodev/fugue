//! The lock state, the data key and the transitions between them.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{IdGenerator, Random};
use fugue_platform::redact::Secret;
use tokio::sync::watch;
use tokio_util::task::TaskTracker;

use crate::observe::{Guards, Snapshot, State};
use crate::store::KeyringStore;
use crate::throttle::Throttle;

/// The error of every operation that needs the data key while the vault is not unlocked.
pub(crate) fn locked() -> Error {
    Error::new(Code::FailedPrecondition, "vault is locked")
}

/// Owns the lock state and holds the data key in memory only while unlocked. Clones share it.
///
/// Two locks, always taken in this order. `lifecycle` serializes state changes and guard calls; it
/// is never held across a key derivation or a store call, so [`Vault::lock`] does not wait for
/// either. `state` is held for reading while the key is in use, so a lock cannot wipe it under a
/// seal or an open.
#[derive(Clone)]
pub struct Vault {
    pub(crate) shared: Arc<Shared>,
}

pub(crate) struct Shared {
    pub(crate) store: Box<dyn KeyringStore>,
    pub(crate) random: Arc<dyn Random>,
    pub(crate) throttle: Throttle,
    pub(crate) work: TaskTracker,
    /// One unlock attempt at a time: a second one is refused, not queued.
    pub(crate) attempt: Arc<tokio::sync::Mutex<()>>,
    /// One key derivation at a time: a stored keyring may ask for 256 MiB.
    pub(crate) derive: Arc<tokio::sync::Mutex<()>>,
    lifecycle: Mutex<Lifecycle>,
    state: RwLock<Inner>,
    pub(crate) events: watch::Sender<Snapshot>,
}

#[derive(Default)]
pub(crate) struct Lifecycle {
    /// Grows with every lock. A key derived for an older one is never installed.
    pub(crate) locks: u64,
    pub(crate) stopping: bool,
    pub(crate) guards: Guards,
}

pub(crate) struct Inner {
    pub(crate) snapshot: Snapshot,
    /// Wiped when dropped. It outlives `Unlocked` only while the lock guards run.
    pub(crate) data_key: Option<Secret<Vec<u8>>>,
}

impl Shared {
    pub(crate) fn lifecycle(&self) -> MutexGuard<'_, Lifecycle> {
        self.lifecycle.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn read(&self) -> RwLockReadGuard<'_, Inner> {
        self.state.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Inner> {
        self.state.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Moves to `to`, together with the key when one is given, and tells subscribers and guards.
    /// A move to the current state changes neither the revision nor anything they see.
    pub(crate) fn transition(&self, lifecycle: &Lifecycle, to: State, data_key: Option<Secret<Vec<u8>>>) {
        let snapshot = {
            let mut inner = self.write();
            if data_key.is_some() {
                inner.data_key = data_key;
            }
            if inner.snapshot.state == to {
                return;
            }
            inner.snapshot.revision += 1;
            inner.snapshot.state = to;
            inner.snapshot.clone()
        };
        // Sent with `state` released, so that a subscriber holding the borrowed value while it
        // calls the vault cannot deadlock it; `lifecycle` keeps the order.
        self.events.send_replace(snapshot.clone());
        lifecycle.guards.run(&snapshot);
    }
}

impl Vault {
    /// A locked vault, or a not-configured one when the store confirms that no keyring exists. A
    /// store error leaves it locked: the state is unknown, so gated operations stay closed.
    ///
    /// It reads the store on the calling thread.
    pub fn new(
        store: impl KeyringStore + 'static,
        ids: &dyn IdGenerator,
        random: Arc<dyn Random>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, Error> {
        let incarnation = ids.new_id().map_err(|err| Error::wrap(Code::Internal, "vault incarnation failed", err))?;
        let state = match store.load() {
            Ok(None) => State::NotConfigured,
            Ok(Some(_)) | Err(_) => State::Locked,
        };
        let snapshot = Snapshot { incarnation, revision: 0, state };
        let shared = Shared {
            store: Box::new(store),
            random,
            throttle: Throttle::new(clock),
            work: TaskTracker::new(),
            attempt: Arc::default(),
            derive: Arc::default(),
            lifecycle: Mutex::default(),
            events: watch::Sender::new(snapshot.clone()),
            state: RwLock::new(Inner { snapshot, data_key: None }),
        };
        Ok(Self { shared: Arc::new(shared) })
    }

    /// Moves to locked and then wipes the data key. The state changes first, which waits for
    /// seals and opens in flight; from then on they fail. Guards see the locked snapshot before
    /// the key is wiped. A setup or unlock still deriving a key will not install it.
    pub fn lock(&self) {
        let mut lifecycle = self.shared.lifecycle();
        self.lock_held(&mut lifecycle);
    }

    fn lock_held(&self, lifecycle: &mut Lifecycle) {
        lifecycle.locks += 1;
        if self.shared.read().snapshot.state != State::Unlocked {
            return;
        }
        self.shared.transition(lifecycle, State::Locked, None);
        self.shared.write().data_key = None;
    }

    /// Runs `action` only while `expected` still names the current unlocked epoch; a lock waits
    /// for it. Read the protected data first and publish it inside `action`, so that a lock
    /// during any of those reads refuses the result. Keep `action` to a publication or a bounded
    /// commit, never network work, and do not call the vault in it.
    pub fn with_unlocked<T>(&self, expected: &Snapshot, action: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let inner = self.shared.read();
        if expected.state != State::Unlocked || inner.snapshot != *expected {
            return Err(locked());
        }
        action()
    }

    /// Locks for good and waits up to `deadline` for derivations in flight to end. A blocked one
    /// cannot be stopped: it is then `deadline_exceeded`, and its key is discarded when it ends.
    pub async fn shutdown(&self, deadline: Duration) -> Result<(), Error> {
        {
            let mut lifecycle = self.shared.lifecycle();
            lifecycle.stopping = true;
            self.lock_held(&mut lifecycle);
        }
        self.shared.work.close();
        tokio::time::timeout(deadline, self.shared.work.wait())
            .await
            .map_err(|_| Error::new(Code::DeadlineExceeded, "vault work did not end in time"))
    }
}

/// The state only.
impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault").field("snapshot", &self.snapshot()).finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use fugue_platform::clock::SystemClock;
    use fugue_platform::ids::{OsRandom, Sequence};

    use super::*;

    struct Empty;

    impl KeyringStore for Empty {
        fn load(&self) -> Result<Option<Vec<u8>>, Error> {
            Ok(None)
        }

        fn create(&self, _: &[u8]) -> Result<(), Error> {
            Ok(())
        }
    }

    /// Only the inside of the crate can see whether the key is still there.
    #[test]
    fn guards_see_the_locked_state_before_the_key_is_wiped() {
        let vault = Vault::new(Empty, &Sequence::new("inc"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap();
        vault.shared.transition(&vault.shared.lifecycle(), State::Unlocked, Some(Secret::new(vec![7; 32])));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (inside, log) = (Arc::downgrade(&vault.shared), Arc::clone(&seen));
        vault.register_lock_guard(move |snapshot| {
            let key_held = inside.upgrade().is_some_and(|shared| shared.read().data_key.is_some());
            log.lock().unwrap().push((snapshot.state, key_held));
        });
        vault.lock();
        assert_eq!(*seen.lock().unwrap(), [(State::Unlocked, true), (State::Locked, true)]);
        assert!(vault.shared.read().data_key.is_none());
    }
}
