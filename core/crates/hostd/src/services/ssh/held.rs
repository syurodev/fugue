//! The secrets that are kept in memory only: those of `UNTIL_RESTART` configurations and those
//! `ProvideSecret` hands to a `NEVER` one. A vault lock drops them all. Every insert happens
//! inside `Vault::with_unlocked`, which a lock waits for, so none is stored after the lock ran.
//!
//! No call into the vault is made while the maps are locked.
//!
//! Each secret is kept with what it was given for, and is taken only by a connection that asks the
//! same: a change of the configuration and the drop of its secret are not one step.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::redact::Secret;
use tokio::task::AbortHandle;

use super::model::{Auth, Config};
use super::store::Body;

/// What a secret was given for: the method it answers, the server a password goes to, or the key
/// file a passphrase opens (which goes to no server).
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Purpose {
    auth: Auth,
    /// Host, port, user and jump, for a password.
    server: Option<(String, u32, String, String)>,
    /// For a passphrase.
    key_path: String,
}

impl Purpose {
    pub(super) fn new(auth: Auth, host: &str, port: u32, user: &str, jump: &str, key_path: &str) -> Self {
        let server = (auth == Auth::Password).then(|| (host.to_owned(), port, user.to_owned(), jump.to_owned()));
        let key_path = if auth == Auth::KeyFile { key_path.to_owned() } else { String::new() };
        Self { auth, server, key_path }
    }

    pub(super) fn of(config: &Config) -> Self {
        Self::new(config.auth, &config.host, config.port, &config.user, &config.proxy_jump_id, &config.key_path)
    }

    pub(super) fn of_row(body: &Body) -> Self {
        Self::new(body.auth, &body.host, body.port, &body.user, &body.proxy_jump_id, &body.key_path)
    }
}

struct Given {
    value: Secret<Vec<u8>>,
    purpose: Purpose,
}

/// How long a provided secret waits for a connection attempt.
pub(crate) const PROVIDED_TTL: Duration = Duration::from_secs(120);

struct Provided {
    given: Given,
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
    until_restart: HashMap<String, Given>,
    provided: HashMap<String, Provided>,
    generations: u64,
}

#[derive(Default)]
pub(crate) struct Held(Mutex<Maps>);

impl Held {
    fn maps(&self) -> MutexGuard<'_, Maps> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn keep(&self, id: &str, purpose: Purpose, value: Secret<Vec<u8>>) {
        self.maps().until_restart.insert(id.to_owned(), Given { value, purpose });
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

    /// The passphrase or password of an `UNTIL_RESTART` configuration, when it was given for this.
    pub(crate) fn kept_secret(&self, id: &str, purpose: &Purpose) -> Option<Secret<Vec<u8>>> {
        self.maps().until_restart.get(id).filter(|given| given.purpose == *purpose).map(|given| given.value.clone())
    }

    /// Takes the secret provided for `id`: one attempt that asks what it was given for gets it.
    /// Another attempt leaves it.
    pub(crate) fn take(&self, id: &str, purpose: &Purpose) -> Option<Secret<Vec<u8>>> {
        let mut maps = self.maps();
        maps.provided.get(id).filter(|provided| provided.given.purpose == *purpose)?;
        maps.provided.remove(id).map(|mut provided| std::mem::take(&mut provided.given.value))
    }

    /// Holds `value` for `id` until [`PROVIDED_TTL`] has passed, in place of an earlier one.
    /// Runs inside a runtime, which clears the entry when its time is up.
    pub(crate) fn provide(self: &Arc<Self>, id: &str, purpose: Purpose, value: Secret<Vec<u8>>) {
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
        let given = Given { value, purpose };
        maps.provided.insert(id.to_owned(), Provided { given, generation, expiry: expiry.abort_handle() });
    }

    /// Drops every secret. It only removes from maps, so the lock guard may call it.
    pub(crate) fn clear(&self) {
        let mut maps = self.maps();
        maps.until_restart.clear();
        maps.provided.clear();
    }

    #[cfg(test)]
    pub(crate) fn kept(&self, id: &str) -> Option<Vec<u8>> {
        self.maps().until_restart.get(id).map(|g| g.value.reveal().clone())
    }

    #[cfg(test)]
    pub(crate) fn provided(&self, id: &str) -> Option<Vec<u8>> {
        self.maps().provided.get(id).map(|p| p.given.value.reveal().clone())
    }
}
