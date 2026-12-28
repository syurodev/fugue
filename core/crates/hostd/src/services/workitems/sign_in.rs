//! Whether `gh` is signed in, asked once for everyone who reads with it: the refresh of the work
//! items and the pull requests of the sessions. An answer holds for [`AUTH_TTL`], a check that
//! failed for [`FAILED_TTL`].
//!
//! Callers: `mod`, `refresh` and `session_pulls`.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::SystemTime;

use fugue_platform::clock::Clock;

use super::gh::{Failed, Gh, StillWanted};
use super::pr::Reader;
use super::refresh::{fresh, AUTH_TTL, FAILED_TTL};

#[derive(Default)]
struct Asked {
    /// The last answer that was one.
    reader: Reader,
    /// When `gh` was asked last, and what came of it.
    last: Option<(SystemTime, Result<Reader, Failed>)>,
}

pub(super) struct SignIn {
    gh: Arc<Gh>,
    clock: Arc<dyn Clock>,
    asked: Mutex<Asked>,
    /// Told when an answer differs from the one before, whoever asked.
    changed: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl SignIn {
    pub(super) fn new(gh: Arc<Gh>, clock: Arc<dyn Clock>) -> Self {
        Self { gh, clock, asked: Mutex::default(), changed: OnceLock::new() }
    }

    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the one listener.
    pub(super) fn on_change(&self, changed: impl Fn() + Send + Sync + 'static) {
        // A second one would be a mistake of the host's assembly, and is not taken.
        let _ = self.changed.set(Box::new(changed));
    }

    /// What the last check that could say found; nothing starts.
    pub(super) fn reader(&self) -> Reader {
        self.asked().reader
    }

    pub(super) async fn check(&self, cwd: &Path, wanted: StillWanted<'_>) -> Result<Reader, Failed> {
        if let Some((at, said)) = self.asked().last {
            let ttl = if said.is_ok() { AUTH_TTL } else { FAILED_TTL };
            if fresh(Some(at), self.clock.now(), ttl) {
                return said;
            }
        }
        let said = self.gh.signed_in(cwd, wanted).await.map(|signed_in| if signed_in { Reader::Ok } else { Reader::GhLoggedOut });
        // Nothing was asked, so nothing is held.
        if said == Err(Failed::Withdrawn) {
            return said;
        }
        let changed = {
            let mut asked = self.asked();
            let was = asked.reader;
            if let Ok(reader) = said {
                asked.reader = reader;
            }
            asked.last = Some((self.clock.now(), said));
            asked.reader != was
        };
        if let Some(tell) = self.changed.get().filter(|_| changed) {
            tell();
        }
        said
    }
}
