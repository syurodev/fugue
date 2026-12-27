//! The redaction seam. Every text that leaves the host goes through a [`Masker`].

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use fugue_platform::errcode::Error;
use fugue_platform::redact::Secret;
use fugue_secretstore::{Redactor as SecretRedactor, SecretStore};
use fugue_transcript::Redactor;
use fugue_vault::{Snapshot, State, Vault};
use futures::future::BoxFuture;
use futures::FutureExt;

/// What another module holds in memory only and has given to the mask.
/// The function takes how many are wanted, so that no more of them are copied.
pub(crate) type HeldValues = Box<dyn Fn(usize) -> Vec<Secret<Vec<u8>>> + Send + Sync>;

/// How many held values are given again, which leaves the rest of the 256 places of the one-time
/// values to the ones typed once.
const MAX_HELD_AGAIN: usize = 192;

/// A redactor whose values can change: what was redacted under an older generation is stale.
pub(crate) trait Masker: Redactor + Send + Sync {
    fn generation(&self) -> u64;

    /// Waits until the protected values of the present unlock are masked. A read awaits it before
    /// it opens protected content; an error means they could not be read.
    fn ready(&self) -> BoxFuture<'_, Result<(), Error>> {
        async { Ok(()) }.boxed()
    }

    /// Reads the protected values again after one of them changed. After an error, everything is
    /// withheld until a read succeeds.
    fn reread(&self) -> BoxFuture<'_, Result<(), Error>> {
        async { Ok(()) }.boxed()
    }

    /// Masks a value held in memory only from this call on, until the vault locks. It takes a
    /// while: call it on a blocking thread.
    fn mask_once(&self, _value: Secret<Vec<u8>>) {}

    /// Values that have to stay masked while their module holds them: they are given again before
    /// every value added here, so that none is pushed out. Only the first call counts.
    fn keep_masked(&self, _held: HeldValues) {}

    /// The second mask over a string that the projection built from masked text, which may have
    /// decoded an escape (ADR 0010).
    fn again<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.redact(text)
    }
}

/// The redactor of one publisher of live views. It notes the oldest generation anything was
/// masked under since it was last asked, so that a view masked while a value changed is stale.
pub(super) struct Noted {
    mask: Arc<dyn Masker>,
    oldest: AtomicU64,
}

impl Noted {
    pub(super) fn new(mask: Arc<dyn Masker>) -> Self {
        Self { mask, oldest: AtomicU64::new(u64::MAX) }
    }

    pub(super) fn take(&self) -> u64 {
        self.oldest.swap(u64::MAX, Ordering::AcqRel).min(self.mask.generation())
    }
}

impl Redactor for Noted {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        // Before the values are used.
        self.oldest.fetch_min(self.mask.generation(), Ordering::AcqRel);
        self.mask.redact(text)
    }
}

/// The redactor over the secret store. The values are read after each unlock, and until they are
/// every text is withheld: the detectors alone would let a stored value through.
pub(crate) struct Protected {
    pub(super) values: SecretRedactor,
    vault: Vault,
    /// The unlock the values were last read in.
    read_in: Mutex<Option<Snapshot>>,
    /// Counts those reads: what was withheld before one is stale after it.
    reads: AtomicU64,
    reading: tokio::sync::Mutex<()>,
    held: OnceLock<HeldValues>,
    /// One [`Protected::add_once`] at a time: none waits behind another's build between its look at
    /// the vault and the value it gives.
    giving: Mutex<()>,
}

impl Protected {
    pub(crate) fn new(store: SecretStore) -> Self {
        let vault = store.vault().clone();
        Self {
            values: SecretRedactor::new(store),
            vault,
            read_in: Mutex::default(),
            reads: AtomicU64::new(0),
            reading: tokio::sync::Mutex::default(),
            held: OnceLock::new(),
            giving: Mutex::default(),
        }
    }

    /// Masks a value typed once, such as a secret answer, from this call on until the vault
    /// locks. Building the detector takes a while: call it on a blocking thread.
    ///
    /// What another module holds is given again first, and only under the unlock it was copied in.
    /// A lock that lands between that look at the vault and the next line can still leave that one
    /// value in the mask until the lock after it. There it is only hidden from texts.
    pub(crate) fn add_once(&self, value: Secret<Vec<u8>>) {
        let _one = self.giving.lock().unwrap_or_else(PoisonError::into_inner);
        let epoch = self.vault.snapshot();
        // What is held becomes the newest first, so that this value pushes none of it out.
        for held in self.held.get().map(|held| held(MAX_HELD_AGAIN)).unwrap_or_default() {
            if epoch.state != State::Unlocked || self.vault.snapshot() != epoch {
                break;
            }
            self.values.add_ephemeral(held);
        }
        self.values.add_ephemeral(value);
    }

    #[cfg(test)]
    pub(crate) fn is_giving(&self) -> bool {
        self.giving.try_lock().is_err()
    }

    /// Whether the values of `now` are masked. A locked vault has none to mask.
    fn covers(&self, now: &Snapshot) -> bool {
        now.state != State::Unlocked || self.read_in.lock().unwrap_or_else(PoisonError::into_inner).as_ref() == Some(now)
    }

    async fn read_values(&self) -> Result<(), Error> {
        let _one = self.reading.lock().await;
        let now = self.vault.snapshot();
        if self.covers(&now) {
            return Ok(());
        }
        self.read(now).await
    }

    /// The stored values changed: the earlier read of this unlock no longer counts.
    async fn reread_values(&self) -> Result<(), Error> {
        let _one = self.reading.lock().await;
        let read = self.read(self.vault.snapshot()).await;
        if read.is_err() {
            *self.read_in.lock().unwrap_or_else(PoisonError::into_inner) = None;
            self.reads.fetch_add(1, Ordering::Release);
        }
        read
    }

    /// Reads the values of the unlock `now`; the caller holds `reading`.
    async fn read(&self, now: Snapshot) -> Result<(), Error> {
        let before = self.values.installs();
        let read = self.values.rebuild().await;
        // Locked meanwhile: the next read looks again.
        if self.vault.snapshot() != now {
            return Ok(());
        }
        // A row that does not open is reported after the other values are installed. A store that
        // could not be read installs nothing, and nothing is shown.
        if let Err(err) = read {
            if self.values.installs() == before {
                return Err(err);
            }
        }
        *self.read_in.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
        self.reads.fetch_add(1, Ordering::Release);
        Ok(())
    }
}

impl Redactor for Protected {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if text.is_empty() || self.covers(&self.vault.snapshot()) {
            self.values.redact(text)
        } else {
            Cow::Borrowed("[withheld]")
        }
    }
}

impl Masker for Protected {
    fn mask_once(&self, value: Secret<Vec<u8>>) {
        self.add_once(value);
    }

    fn keep_masked(&self, held: HeldValues) {
        let _ = self.held.set(held);
    }

    fn generation(&self) -> u64 {
        self.values.generation().wrapping_add(self.reads.load(Ordering::Acquire))
    }

    fn ready(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.read_values().boxed()
    }

    fn reread(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.reread_values().boxed()
    }
}
