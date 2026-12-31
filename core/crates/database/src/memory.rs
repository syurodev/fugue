//! The secrets the host holds in memory only: the `UNTIL_RESTART` ones, the ones handed over for
//! one attempt of a `NEVER` connection and the passwords of parsed URLs. Every value is wiped when
//! it is dropped.
//!
//! The vault's lock guard takes this lock while the vault's own is held, so nothing here calls the
//! vault or waits for anything.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::Error;
use fugue_platform::redact::Secret;

use crate::model::{Connection, SslMode};
use crate::validate::invalid;

/// How long a provided password waits for a connection attempt.
pub(crate) const PROVIDED_TTL: Duration = Duration::from_secs(2 * 60);
/// How long the password of a parsed URL waits for the save or test that follows.
pub(crate) const PENDING_TTL: Duration = Duration::from_secs(5 * 60);
pub(crate) const MAX_PENDING: usize = 8;
pub(crate) const MAX_PROVIDED: usize = 64;

/// One of the two secrets of a connection.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Slot {
    Password,
    KeyPassword,
}

impl Slot {
    /// The two names of the slot's record in the secret store; the first is the Go host's. A
    /// replacement is written under the one the connection does not name, so that a save that
    /// fails leaves the old value as it was.
    pub(crate) fn secret_names(self, connection_id: &str) -> [String; 2] {
        let kind = match self {
            Self::Password => "password",
            Self::KeyPassword => "keypass",
        };
        let first = format!("database.{connection_id}.{kind}");
        let second = format!("{first}.2");
        [first, second]
    }
}

type Key = (String, Slot);
type Value = Secret<Vec<u8>>;

/// The password of a parsed URL with the endpoint it was read for.
pub(crate) struct Pending {
    pub(crate) password: Value,
    pub(crate) host: String,
    pub(crate) port: u16,
    /// The mode the URL asked for.
    pub(crate) ssl_mode: Option<SslMode>,
    /// The CA file the URL named.
    pub(crate) ssl_ca_path: String,
}

#[derive(Default)]
struct Held {
    kept: HashMap<Key, Value>,
    provided: HashMap<Key, (Value, SystemTime)>,
    pending: HashMap<String, (Pending, SystemTime)>,
    /// Nothing new is held: the service closed.
    closed: bool,
}

#[derive(Default)]
pub(crate) struct Memory {
    held: Mutex<Held>,
}

impl Held {
    /// Drops the secrets that waited too long. `now` is read under the lock of `held`: a time read
    /// before it is older than an entry another call added since, which would count as expired.
    fn purge(&mut self, now: SystemTime) {
        self.provided.retain(|_, (_, at)| !expired(now, *at, PROVIDED_TTL));
        self.pending.retain(|_, (_, at)| !expired(now, *at, PENDING_TTL));
    }
}

/// A clock that went back counts as time passed.
fn expired(now: SystemTime, at: SystemTime, ttl: Duration) -> bool {
    now.duration_since(at).map_or(true, |age| age > ttl)
}

impl Memory {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(crate) fn is_locked(&self) -> bool {
        self.held.try_lock().is_err()
    }

    /// Drops every secret.
    pub(crate) fn clear(&self) {
        let mut held = self.held();
        let closed = held.closed;
        *held = Held { closed, ..Held::default() };
    }

    /// Drops every secret and takes no other.
    pub(crate) fn close(&self) {
        *self.held() = Held { closed: true, ..Held::default() };
    }

    pub(crate) fn keep(&self, id: &str, slot: Slot, value: Value) {
        let mut held = self.held();
        if !held.closed {
            held.kept.insert((id.to_owned(), slot), value);
        }
    }

    pub(crate) fn has(&self, id: &str, slot: Slot) -> bool {
        self.held().kept.contains_key(&(id.to_owned(), slot))
    }

    pub(crate) fn kept(&self, id: &str, slot: Slot) -> Option<Value> {
        self.held().kept.get(&(id.to_owned(), slot)).cloned()
    }

    pub(crate) fn forget(&self, id: &str, slot: Slot) {
        self.held().kept.remove(&(id.to_owned(), slot));
    }

    /// Forgets what was handed over for the next attempt.
    pub(crate) fn drop_provided(&self, id: &str) {
        let mut held = self.held();
        for slot in [Slot::Password, Slot::KeyPassword] {
            held.provided.remove(&(id.to_owned(), slot));
        }
    }

    /// Drops the secrets that waited too long.
    pub(crate) fn purge(&self, clock: &dyn Clock) {
        let mut held = self.held();
        held.purge(clock.now());
    }

    /// At most `limit` of the secrets held now: what has to stay masked.
    pub(crate) fn values(&self, limit: usize) -> Vec<Value> {
        let held = self.held();
        let provided = held.provided.values().map(|(value, _)| value);
        let pending = held.pending.values().map(|(pending, _)| &pending.password);
        held.kept.values().chain(provided).chain(pending).take(limit).cloned().collect()
    }

    /// When the next secret expires; `None` while nothing that expires is held.
    pub(crate) fn next_expiry(&self) -> Option<SystemTime> {
        let held = self.held();
        let provided = held.provided.values().filter_map(|(_, at)| at.checked_add(PROVIDED_TTL));
        let pending = held.pending.values().filter_map(|(_, at)| at.checked_add(PENDING_TTL));
        provided.chain(pending).min()
    }

    /// How many secrets that expire are held.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        let held = self.held();
        held.provided.len() + held.pending.len()
    }

    /// Forgets everything held for a connection.
    pub(crate) fn forget_connection(&self, id: &str) {
        let mut held = self.held();
        for slot in [Slot::Password, Slot::KeyPassword] {
            let key = (id.to_owned(), slot);
            held.kept.remove(&key);
            held.provided.remove(&key);
        }
    }

    /// Holds a secret for the next attempt; the oldest one goes once [`MAX_PROVIDED`] are held.
    pub(crate) fn provide(&self, id: &str, slot: Slot, value: Value, clock: &dyn Clock) {
        if value.is_empty() {
            return;
        }
        let key = (id.to_owned(), slot);
        let mut held = self.held();
        let now = clock.now();
        held.purge(now);
        if !held.provided.contains_key(&key) && held.provided.len() >= MAX_PROVIDED {
            let oldest = held.provided.iter().min_by_key(|(_, (_, at))| *at).map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                held.provided.remove(&oldest);
            }
        }
        if !held.closed {
            held.provided.insert(key, (value, now));
        }
    }

    /// Returns a copy of the provided secret without consuming it or extending its expiry,
    /// unless it waited too long.
    pub(crate) fn peek_provided(&self, id: &str, slot: Slot, clock: &dyn Clock) -> Option<Value> {
        let mut held = self.held();
        held.purge(clock.now());
        held.provided.get(&(id.to_owned(), slot)).map(|(value, _)| value.clone())
    }

    /// Takes the provided secret, unless it waited too long.
    pub(crate) fn take_provided(&self, id: &str, slot: Slot, clock: &dyn Clock) -> Option<Value> {
        let mut held = self.held();
        held.purge(clock.now());
        held.provided.remove(&(id.to_owned(), slot)).map(|(value, _)| value)
    }

    /// Holds the password of a parsed URL under `handle`; expired ones and then the oldest make
    /// room.
    pub(crate) fn keep_pending(&self, handle: String, pending: Pending, clock: &dyn Clock) {
        let mut held = self.held();
        let now = clock.now();
        held.purge(now);
        if held.pending.len() >= MAX_PENDING {
            let oldest = held.pending.iter().min_by_key(|(_, (_, at))| *at).map(|(handle, _)| handle.clone());
            if let Some(oldest) = oldest {
                held.pending.remove(&oldest);
            }
        }
        if !held.closed {
            held.pending.insert(handle, (pending, now));
        }
    }

    /// Checks whether `pending` matches `c` using the same rules as `take_pending`.
    fn pending_matches(pending: &Pending, c: &Connection) -> bool {
        let weaker = pending.ssl_mode.is_some_and(|asked| c.ssl_mode < asked);
        let other_ca = !pending.ssl_ca_path.is_empty() && pending.ssl_ca_path != c.settings.ssl_ca_path;
        let elsewhere = (&pending.host, pending.port) != (&c.settings.host, c.port) || other_ca;
        !(elsewhere || !c.settings.ssh_config_id.is_empty() || weaker)
    }

    /// Returns a copy of the pending password behind `handle` without consuming it, or `None`
    /// when unknown, expired, or for a different endpoint.
    pub(crate) fn peek_pending(&self, handle: &str, c: &Connection, clock: &dyn Clock) -> Option<Value> {
        let mut held = self.held();
        held.purge(clock.now());
        let (pending, _) = held.pending.get(handle)?;
        Self::pending_matches(pending, c).then(|| pending.password.clone())
    }

    /// Takes the password behind `handle`, or `None` when it is unknown or expired: one save gets
    /// it. It is refused, and stays, for another host or port than the URL named, without the CA
    /// file it named, for a weaker SSL mode than it asked for, and for a tunnel it did not name.
    pub(crate) fn take_pending(&self, handle: &str, c: &Connection, clock: &dyn Clock) -> Result<Option<Value>, Error> {
        let mut held = self.held();
        held.purge(clock.now());
        let Some((pending, _)) = held.pending.get(handle) else { return Ok(None) };
        if !Self::pending_matches(pending, c) {
            return Err(invalid(
                "the password of the parsed URL belongs to another endpoint, a weaker SSL mode or a tunnel it did not name",
            ));
        }
        Ok(held.pending.remove(handle).map(|(pending, _)| pending.password))
    }
}
