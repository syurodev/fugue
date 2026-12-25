//! The session keys held in memory, and the barriers a purge puts in front of them.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use fugue_platform::redact::Secret;

/// A wrapped session key ready to be persisted.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionKey {
    pub key_id: String,
    pub wrapped_key: Vec<u8>,
}

/// Lengths only.
impl fmt::Debug for SessionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionKey").field("key_id_len", &self.key_id.len()).field("wrapped_key_len", &self.wrapped_key.len()).finish()
    }
}

struct Entry {
    key: Secret<Vec<u8>>,
    /// The wrapper not yet known to be durable.
    pending: Option<SessionKey>,
}

#[derive(Default)]
struct Sessions {
    keys: HashMap<String, Entry>,
    purged: HashSet<String>,
    purging: HashMap<String, usize>,
}

impl Sessions {
    fn blocked(&self, session_id: &str) -> bool {
        self.purged.contains(session_id) || self.purging.contains_key(session_id)
    }
}

/// Session keys and purge barriers. It knows nothing of the vault: the owner drops every key in a
/// lock guard with [`KeyCache::clear`], and installs one only inside [`crate::Vault::with_unlocked`]
/// of the epoch taken before the key was read.
#[derive(Default)]
pub struct KeyCache {
    sessions: Mutex<Sessions>,
}

impl KeyCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Copies of a cached key and of its pending wrapper.
    pub fn prepared(&self, session_id: &str) -> Option<(Secret<Vec<u8>>, Option<SessionKey>)> {
        let sessions = self.sessions();
        if sessions.blocked(session_id) {
            return None;
        }
        sessions.keys.get(session_id).map(|entry| (entry.key.clone(), entry.pending.clone()))
    }

    /// Caches a key, unless its session is being purged.
    pub fn install(&self, session_id: &str, key: Secret<Vec<u8>>, pending: Option<SessionKey>) -> bool {
        let mut sessions = self.sessions();
        if sessions.blocked(session_id) {
            return false;
        }
        sessions.keys.insert(session_id.to_owned(), Entry { key, pending });
        true
    }

    /// Reconciles a persisted wrapper with the cached candidate.
    pub fn committed(&self, session_id: &str, persisted: &SessionKey) {
        let mut sessions = self.sessions();
        let Some(entry) = sessions.keys.get_mut(session_id) else { return };
        match &entry.pending {
            Some(pending) if pending == persisted => entry.pending = None,
            // A batch prepared earlier may win after the vault epoch changed: reload its durable
            // key rather than keep a different, uncommitted one.
            Some(_) => {
                sessions.keys.remove(session_id);
            }
            None => {}
        }
    }

    /// Drops a pending key the store refused.
    pub fn reject_candidate(&self, session_id: &str, refused: &SessionKey) {
        let mut sessions = self.sessions();
        let pending = sessions.keys.get(session_id).and_then(|entry| entry.pending.as_ref());
        if pending.is_some_and(|pending| pending.wrapped_key == refused.wrapped_key) {
            sessions.keys.remove(session_id);
        }
    }

    /// Revokes a session's key for good.
    pub fn purge(&self, session_id: &str) {
        let mut sessions = self.sessions();
        sessions.purged.insert(session_id.to_owned());
        sessions.keys.remove(session_id);
    }

    /// Blocks access and drops the cached key until [`KeyCache::end_purge`].
    pub fn begin_purge(&self, session_id: &str) {
        let mut sessions = self.sessions();
        *sessions.purging.entry(session_id.to_owned()).or_default() += 1;
        sessions.keys.remove(session_id);
    }

    /// Ends one purge barrier. One without a `begin_purge` lifts nothing.
    pub fn end_purge(&self, session_id: &str, permanent: bool) {
        let mut sessions = self.sessions();
        if let Some(open) = sessions.purging.get_mut(session_id) {
            *open -= 1;
            if *open == 0 {
                sessions.purging.remove(session_id);
            }
        }
        if permanent {
            sessions.purged.insert(session_id.to_owned());
        }
    }

    pub fn is_purged(&self, session_id: &str) -> bool {
        self.sessions().blocked(session_id)
    }

    /// Wipes every cached key. Purge barriers stay.
    pub fn clear(&self) {
        self.sessions().keys.clear();
    }
}
