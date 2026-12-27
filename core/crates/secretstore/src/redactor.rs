//! Masks the stored values and the one-time values in text the host shows or keeps. The detectors
//! over them are dropped, inside the lock call, when the vault locks: from then on token shapes
//! and assignments are still masked, which need nothing protected. Plaintext can outlive the lock
//! call in work already running: a [`Redactor::redact`] finishes with the values it started with,
//! and a detector being built, by [`Redactor::rebuild`] or [`Redactor::add_ephemeral`], holds
//! its values until it is done and discarded.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_secrets::{Detector, Kind, KnownValue};
use fugue_vault::{LockGuardId, State, Vault};
use tokio_util::sync::CancellationToken;

use crate::store::{SecretStore, KNOWN_VALUE_MIN_BYTES};

/// One-time values kept in memory; the oldest goes first.
const MAX_EPHEMERAL: usize = 256;

#[derive(Default)]
struct Held {
    /// Over the stored values.
    stored: Arc<Detector>,
    /// Over `ephemeral`.
    once: Arc<Detector>,
    ephemeral: VecDeque<KnownValue>,
    /// Counts the lock calls, so that a detector built across one is not installed.
    drops: u64,
}

#[derive(Default)]
struct Shared {
    held: Mutex<Held>,
    /// Moves whenever a detector is replaced: a view redacted under an older one is stale.
    generation: AtomicU64,
    /// Moves only when a rebuild installs the stored values.
    installs: AtomicU64,
}

impl Shared {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn changed(&self) {
        self.generation.fetch_add(1, Ordering::Release);
    }

    fn drop_values(&self) {
        let old = {
            let mut held = self.held();
            held.drops += 1;
            self.changed();
            (std::mem::take(&mut held.stored), std::mem::take(&mut held.once), std::mem::take(&mut held.ephemeral))
        };
        drop(old);
    }
}

#[cfg(test)]
type Hook = Arc<dyn Fn() + Send + Sync>;

/// The redactor over the secret store.
pub struct Redactor {
    shared: Arc<Shared>,
    store: SecretStore,
    guard: LockGuardId,
    /// One rebuild at a time, so that an older read never replaces a newer one.
    rebuild: tokio::sync::Mutex<()>,
    /// The same for the one-time values.
    adding: Mutex<()>,
    /// Runs while a rebuild builds its detector.
    #[cfg(test)]
    pub(crate) building: Mutex<Option<Hook>>,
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
        Self {
            shared,
            store,
            guard,
            rebuild: tokio::sync::Mutex::default(),
            adding: Mutex::default(),
            #[cfg(test)]
            building: Mutex::default(),
        }
    }

    fn vault(&self) -> &Vault {
        self.store.vault()
    }

    /// Reads the stored values and replaces their detector. It installs nothing when the vault
    /// locked meanwhile. A failed read keeps the previous detector; a row that does not open is
    /// an error after the others are installed.
    pub async fn rebuild(&self) -> Result<(), Error> {
        let _one = self.rebuild.lock().await;
        let epoch = self.vault().snapshot();
        if epoch.state != State::Unlocked {
            return Ok(());
        }
        let known = self.store.known_values().await?;
        let values = known.values;
        #[cfg(test)]
        let hook = self.building.lock().unwrap_or_else(PoisonError::into_inner).clone();
        // Seconds for a full store: not on the runtime's thread and not under the vault's lock.
        let built = tokio::task::spawn_blocking(move || {
            let detector = Arc::new(Detector::new(&values));
            #[cfg(test)]
            if let Some(hook) = hook {
                hook();
            }
            detector
        })
        .await
        .map_err(|e| Error::wrap(Code::Internal, "build the secret detector", e))?;
        // Locked since the read: the guard has dropped the values and this one is dropped too.
        let replaced = self.vault().with_unlocked(&epoch, || {
            let mut held = self.shared.held();
            self.shared.changed();
            self.shared.installs.fetch_add(1, Ordering::Release);
            Ok(std::mem::replace(&mut held.stored, built))
        });
        drop(replaced);
        known.failed.map_or(Ok(()), Err)
    }

    /// Masks a one-time value, such as a typed secret answer, from this call on, whatever the
    /// vault's state. It is dropped the next time the vault goes from unlocked to locked, or when
    /// [`MAX_EPHEMERAL`] other values came after its last call.
    pub fn add_ephemeral(&self, value: Secret<Vec<u8>>) {
        if value.reveal().len() < KNOWN_VALUE_MIN_BYTES {
            return;
        }
        let _one = self.adding.lock().unwrap_or_else(PoisonError::into_inner);
        let (values, drops) = {
            let mut held = self.shared.held();
            // An equal value is in the detector already: it becomes the newest and takes no second
            // place. `adding` is held, so no build of it is under way, and a lock empties the list.
            if let Some(at) = held.ephemeral.iter().position(|known| known.value.reveal() == value.reveal()) {
                if let Some(known) = held.ephemeral.remove(at) {
                    held.ephemeral.push_back(known);
                }
                return;
            }
            if held.ephemeral.len() >= MAX_EPHEMERAL {
                held.ephemeral.pop_front();
            }
            held.ephemeral.push_back(KnownValue { value, kind: Kind::Vault, key: String::new() });
            (held.ephemeral.iter().cloned().collect::<Vec<_>>(), held.drops)
        };
        let built = Arc::new(Detector::new(&values));
        let replaced = {
            let mut held = self.shared.held();
            (held.drops == drops).then(|| {
                self.shared.changed();
                std::mem::replace(&mut held.once, built)
            })
        };
        drop(replaced);
    }

    /// `text` with every finding masked.
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let (stored, once) = {
            let held = self.shared.held();
            (Arc::clone(&held.stored), Arc::clone(&held.once))
        };
        let findings = fugue_secrets::find_all(&[&stored, &once], text);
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

    /// The count of installs of the stored values. A [`Redactor::rebuild`] that read nothing
    /// does not move it, whatever else moves [`Redactor::generation`].
    pub fn installs(&self) -> u64 {
        self.shared.installs.load(Ordering::Acquire)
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
