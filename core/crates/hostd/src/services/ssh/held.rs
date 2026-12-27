//! The secrets that are kept in memory only: those of `UNTIL_RESTART` configurations and those
//! `ProvideSecret` hands to a `NEVER` one. A vault lock drops them all. Every insert happens
//! inside `Vault::with_unlocked`, which a lock waits for, so none is stored after the lock ran.
//!
//! No call into the vault is made while the maps are locked.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::redact::Secret;
use tokio::task::AbortHandle;

/// How long a provided secret waits for a connection attempt.
pub(crate) const PROVIDED_TTL: Duration = Duration::from_secs(120);

struct Provided {
    value: Secret<Vec<u8>>,
    generation: u64,
    expiry: AbortHandle,
}

impl Drop for Provided {
    fn drop(&mut self) {
        self.expiry.abort();
    }
}

#[derive(Default)]
struct Maps {
    until_restart: HashMap<String, Secret<Vec<u8>>>,
    provided: HashMap<String, Provided>,
    generations: u64,
}

#[derive(Default)]
pub(crate) struct Held(Mutex<Maps>);

impl Held {
    fn maps(&self) -> MutexGuard<'_, Maps> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn keep(&self, id: &str, value: Secret<Vec<u8>>) {
        self.maps().until_restart.insert(id.to_owned(), value);
    }

    pub(crate) fn forget(&self, id: &str) {
        self.maps().until_restart.remove(id);
    }

    pub(crate) fn drop_provided(&self, id: &str) {
        self.maps().provided.remove(id);
    }

    /// Drops what is held for a configuration that is gone.
    pub(crate) fn drop_all(&self, id: &str) {
        let mut maps = self.maps();
        maps.until_restart.remove(id);
        maps.provided.remove(id);
    }

    pub(crate) fn keeps(&self, id: &str) -> bool {
        self.maps().until_restart.contains_key(id)
    }

    /// The passphrase or password of an `UNTIL_RESTART` configuration.
    pub(crate) fn kept_secret(&self, id: &str) -> Option<Secret<Vec<u8>>> {
        self.maps().until_restart.get(id).cloned()
    }

    /// Takes the secret provided for `id`: one attempt gets it.
    pub(crate) fn take(&self, id: &str) -> Option<Secret<Vec<u8>>> {
        self.maps().provided.remove(id).map(|mut provided| std::mem::take(&mut provided.value))
    }

    /// Holds `value` for `id` until [`PROVIDED_TTL`] has passed, in place of an earlier one.
    /// Runs inside a runtime, which clears the entry when its time is up.
    pub(crate) fn provide(self: &Arc<Self>, id: &str, value: Secret<Vec<u8>>) {
        let mut maps = self.maps();
        maps.generations += 1;
        let generation = maps.generations;
        let (held, key) = (Arc::downgrade(self), id.to_owned());
        // Spawned under the lock, so that the entry is there before it can expire.
        let expiry = tokio::spawn(async move {
            tokio::time::sleep(PROVIDED_TTL).await;
            let Some(held) = held.upgrade() else { return };
            let mut maps = held.maps();
            if maps.provided.get(&key).is_some_and(|p| p.generation == generation) {
                maps.provided.remove(&key);
            }
        });
        maps.provided.insert(id.to_owned(), Provided { value, generation, expiry: expiry.abort_handle() });
    }

    /// Drops every secret. It only removes from maps, so the lock guard may call it.
    pub(crate) fn clear(&self) {
        let mut maps = self.maps();
        maps.until_restart.clear();
        maps.provided.clear();
    }

    #[cfg(test)]
    pub(crate) fn kept(&self, id: &str) -> Option<Vec<u8>> {
        self.maps().until_restart.get(id).map(|v| v.reveal().clone())
    }

    #[cfg(test)]
    pub(crate) fn provided(&self, id: &str) -> Option<Vec<u8>> {
        self.maps().provided.get(id).map(|p| p.value.reveal().clone())
    }
}
