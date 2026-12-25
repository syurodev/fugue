//! Masks the stored values in text the host shows or keeps. The detector over them is built while
//! the vault is unlocked and dropped, inside the lock call, when it locks: from then on token
//! shapes and assignments are still masked, which need nothing protected.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::Error;
use fugue_platform::redact::Secret;
use fugue_secrets::{Detector, Kind, KnownValue};
use fugue_vault::{LockGuardId, State, Vault};
use tokio_util::sync::CancellationToken;

use crate::store::{SecretStore, KNOWN_VALUE_MIN_BYTES};

/// One-time values kept in memory; the oldest goes first.
const MAX_EPHEMERAL: usize = 256;

#[derive(Default)]
struct Held {
    detector: Arc<Detector>,
    ephemeral: VecDeque<KnownValue>,
}

#[derive(Default)]
struct Shared {
    held: Mutex<Held>,
    /// Moves whenever the detector is replaced: a view redacted under an older one is stale.
    generation: AtomicU64,
}

impl Shared {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn drop_values(&self) {
        let mut held = self.held();
        held.detector = Arc::default();
        held.ephemeral.clear();
        self.generation.fetch_add(1, Ordering::Release);
    }
}

/// The redactor over the secret store.
pub struct Redactor {
    shared: Arc<Shared>,
    store: SecretStore,
    guard: LockGuardId,
    /// One rebuild at a time, so that an older read never replaces a newer one.
    rebuild: tokio::sync::Mutex<()>,
}

impl Redactor {
    /// Registers the lock guard. [`Redactor::run`] rebuilds on each unlock.
    pub fn new(store: SecretStore) -> Self {
        let shared = Arc::new(Shared::default());
        let guarded = Arc::clone(&shared);
        let guard = store.vault().register_lock_guard(move |snapshot| {
            if snapshot.state != State::Unlocked {
                guarded.drop_values();
            }
        });
        Self { shared, store, guard, rebuild: tokio::sync::Mutex::default() }
    }

    fn vault(&self) -> &Vault {
        self.store.vault()
    }

    /// Reads the stored values and replaces the detector. It installs nothing when the vault
    /// locked meanwhile. A failed read keeps the previous detector.
    pub async fn rebuild(&self) -> Result<(), Error> {
        let _one = self.rebuild.lock().await;
        let epoch = self.vault().snapshot();
        if epoch.state != State::Unlocked {
            return Ok(());
        }
        let mut values = self.store.known_values().await?;
        let installed = self.vault().with_unlocked(&epoch, || {
            let mut held = self.shared.held();
            values.extend(held.ephemeral.iter().cloned());
            held.detector = Arc::new(Detector::new(&values));
            self.shared.generation.fetch_add(1, Ordering::Release);
            Ok(())
        });
        // Locked since the read: the guard has dropped the values and this read is dropped too.
        drop(installed);
        Ok(())
    }

    /// Masks a one-time value from now on. Nothing is kept while locked.
    pub async fn add_ephemeral(&self, value: Secret<Vec<u8>>) -> Result<(), Error> {
        if value.reveal().len() < KNOWN_VALUE_MIN_BYTES {
            return Ok(());
        }
        let epoch = self.vault().snapshot();
        let added = self.vault().with_unlocked(&epoch, || {
            let mut held = self.shared.held();
            if held.ephemeral.len() >= MAX_EPHEMERAL {
                held.ephemeral.pop_front();
            }
            held.ephemeral.push_back(KnownValue { value, kind: Kind::Vault, key: String::new() });
            Ok(())
        });
        if added.is_ok() {
            self.rebuild().await?;
        }
        Ok(())
    }

    /// `text` with every finding masked.
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let detector = Arc::clone(&self.shared.held().detector);
        let findings = detector.find(text);
        if findings.is_empty() {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(fugue_secrets::mask(text, &findings))
        }
    }

    /// The count of detector replacements.
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }

    /// Rebuilds at each unlock until `cancel`. `report` receives a failed rebuild; the next
    /// change retries.
    pub async fn run(&self, cancel: CancellationToken, report: impl Fn(&Error)) {
        let mut changes = self.vault().observe();
        loop {
            if let Err(error) = self.rebuild().await {
                report(&error);
            }
            tokio::select! {
                () = cancel.cancelled() => return,
                alive = changes.changed() => if !alive { return },
            }
        }
    }
}

impl Drop for Redactor {
    fn drop(&mut self) {
        self.store.vault().remove_lock_guard(self.guard);
    }
}
