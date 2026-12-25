//! The redaction seam. Every text that leaves the host goes through a [`Masker`].

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use fugue_platform::errcode::Error;
use fugue_secretstore::{Redactor as SecretRedactor, SecretStore};
use fugue_transcript::Redactor;
use fugue_vault::{Snapshot, State, Vault};
use futures::future::BoxFuture;
use futures::FutureExt;

/// A redactor whose values can change: what was redacted under an older generation is stale.
pub(crate) trait Masker: Redactor + Send + Sync {
    fn generation(&self) -> u64;

    /// Waits until the protected values of the present unlock are masked. A read awaits it before
    /// it opens protected content; an error means they could not be read.
    fn ready(&self) -> BoxFuture<'_, Result<(), Error>> {
        async { Ok(()) }.boxed()
    }

    /// The second mask over a string that the projection built from masked text, which may have
    /// decoded an escape (ADR 0010).
    fn again<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.redact(text)
    }
}

/// The redactor over the secret store. The values are read after each unlock, and until they are
/// every text is withheld: the detectors alone would let a stored value through.
pub(crate) struct Protected {
    values: SecretRedactor,
    vault: Vault,
    /// The unlock the values were last read in.
    read_in: Mutex<Option<Snapshot>>,
    /// Counts those reads: what was withheld before one is stale after it.
    reads: AtomicU64,
    reading: tokio::sync::Mutex<()>,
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
        }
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
        let before = self.values.generation();
        let read = self.values.rebuild().await;
        // Locked meanwhile: the next read looks again.
        if self.vault.snapshot() != now {
            return Ok(());
        }
        // A row that does not open is reported after the other values are in place, which moves the
        // generation. A store that could not be read moves nothing, and nothing is shown.
        if let Err(err) = read {
            if self.values.generation() == before {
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
    fn generation(&self) -> u64 {
        self.values.generation().wrapping_add(self.reads.load(Ordering::Acquire))
    }

    fn ready(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.read_values().boxed()
    }
}
