//! The lock state, the data key and the transitions between them.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{IdGenerator, Random};
use fugue_platform::redact::Secret;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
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
    pub(crate) throttle: Arc<Throttle>,
    pub(crate) work: TaskTracker,
    /// Cancelled by shutdown: no new work, and nobody keeps waiting to start some.
    pub(crate) stop: CancellationToken,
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
    pub(crate) guards: Guards,
}

/// Wipes the data key when dropped, so that no unwind out of a lock can skip it.
struct Wipe<'a>(&'a Shared);

impl Drop for Wipe<'_> {
    fn drop(&mut self) {
        self.0.write().data_key = None;
    }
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
        // `lifecycle`, held by the caller, keeps the publications in order.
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
            throttle: Arc::new(Throttle::new(clock)),
            work: TaskTracker::new(),
            stop: CancellationToken::new(),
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
        let _wipe = Wipe(&self.shared);
        self.shared.transition(lifecycle, State::Locked, None);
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
            self.shared.stop.cancel();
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
    use std::sync::Weak;
    use std::time::Duration;

    use fugue_platform::clock::SystemClock;
    use fugue_platform::ids::{OsRandom, Sequence};

    use super::*;

    /// A store in memory that notes, at each call, whether the derive slot was held.
    #[derive(Clone, Default)]
    struct Probe {
        keyring: Arc<Mutex<Option<Vec<u8>>>>,
        vault: Arc<Mutex<Weak<Shared>>>,
        slot_held: Arc<Mutex<Vec<bool>>>,
    }

    impl Probe {
        fn note(&self) {
            if let Some(shared) = self.vault.lock().unwrap().upgrade() {
                self.slot_held.lock().unwrap().push(shared.derive.try_lock().is_err());
            }
        }
    }

    impl KeyringStore for Probe {
        fn load(&self) -> Result<Option<Vec<u8>>, Error> {
            self.note();
            Ok(self.keyring.lock().unwrap().clone())
        }

        fn create(&self, keyring: &[u8], _caller: &Weak<()>) -> Result<(), Error> {
            self.note();
            *self.keyring.lock().unwrap() = Some(keyring.to_vec());
            Ok(())
        }
    }

    fn vault_over(store: Probe) -> Vault {
        Vault::new(store, &Sequence::new("inc"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap()
    }

    /// A vault made unlocked without a derivation.
    fn unlocked() -> Vault {
        let vault = vault_over(Probe::default());
        vault.shared.transition(&vault.shared.lifecycle(), State::Unlocked, Some(Secret::new(vec![7; 32])));
        vault
    }

    /// Only the inside of the crate can see whether the key is still there. A guard of the locked
    /// state must be refused although it is.
    #[test]
    fn guards_see_the_locked_state_before_the_key_is_wiped() {
        let vault = unlocked();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (inside, log) = (Arc::downgrade(&vault.shared), Arc::clone(&seen));
        vault.register_lock_guard(move |snapshot| {
            let Some(shared) = inside.upgrade() else { return };
            let key_held = shared.read().data_key.is_some();
            let binding = crate::RecordBinding { record_type: "t", record_id: "r", key_id: "k" };
            let refused = Vault { shared }.seal_record(binding, b"body").err().map(|err| err.code());
            log.lock().unwrap().push((snapshot.state, key_held, refused));
        });
        vault.lock();
        assert_eq!(*seen.lock().unwrap(), [(State::Unlocked, true, None), (State::Locked, true, Some(Code::FailedPrecondition))]);
        assert!(vault.shared.read().data_key.is_none());
    }

    /// A panic value whose destructor panics.
    struct Bomb;

    impl Drop for Bomb {
        fn drop(&mut self) {
            std::panic::resume_unwind(Box::new("again"));
        }
    }

    #[test]
    fn a_panic_value_that_panics_when_dropped_stops_neither_guards_nor_the_wipe() {
        let vault = unlocked();
        vault.register_lock_guard(|snapshot| {
            if snapshot.state == State::Locked {
                std::panic::resume_unwind(Box::new(Bomb));
            }
        });
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        vault.register_lock_guard(move |snapshot| log.lock().unwrap().push(snapshot.state));
        vault.lock();
        assert_eq!(*seen.lock().unwrap(), [State::Unlocked, State::Locked]);
        assert!(vault.shared.read().data_key.is_none());
    }

    #[test]
    fn a_lock_that_unwinds_still_wipes_the_key() {
        let vault = unlocked();
        // The revision overflows in the transition: an unwind that no guard containment sees.
        vault.shared.write().snapshot.revision = u64::MAX;
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| vault.lock())).is_err());
        assert!(vault.shared.read().data_key.is_none());
    }

    #[test]
    fn an_action_runs_with_the_state_held() {
        let vault = unlocked();
        let held = vault.with_unlocked(&vault.snapshot(), || Ok(vault.shared.state.try_write().is_err()));
        assert!(held.unwrap());
    }

    #[tokio::test]
    async fn setup_and_unlock_hold_the_derive_slot_around_the_store() {
        let store = Probe::default();
        let vault = vault_over(store.clone());
        *store.vault.lock().unwrap() = Arc::downgrade(&vault.shared);
        vault.setup(Secret::new(b"long enough".to_vec())).await.unwrap();
        vault.lock();
        vault.unlock(Secret::new(b"long enough".to_vec())).await.unwrap();
        assert_eq!(*store.slot_held.lock().unwrap(), [true, true, true]);
    }

    #[tokio::test]
    async fn a_lock_wins_over_a_setup_still_queued_for_the_derive_slot() {
        let vault = vault_over(Probe::default());
        let slot = vault.shared.derive.clone().lock_owned().await;
        let mut setup = std::pin::pin!(vault.setup(Secret::new(b"long enough".to_vec())));
        // Polled once: it is now waiting for the slot.
        assert!(tokio::time::timeout(Duration::ZERO, setup.as_mut()).await.is_err());
        vault.lock();
        drop(slot);
        setup.await.unwrap();
        assert_eq!(vault.snapshot().state, State::Locked);
        assert!(vault.shared.read().data_key.is_none());
    }
}
