//! The requests of a session that no account of `gh` could see (FUG-713), so that its card can
//! say so. Held in memory, and emptied at a lock with the rest.
//!
//! Callers: `read`, `decide` and `mod`.

use fugue_vault::Snapshot;

use super::read::{at, HELD};
use super::{held, Shared};

impl Shared {
    pub(super) fn unseen(&self, session: &str) -> bool {
        held(&self.waiting.cache).unseen.contains_key(session)
    }

    /// No account could see a request of `session`; true when the card did not say so yet.
    pub(super) fn not_seen(&self, session: &str, repo: &str, number: i64, under: &Snapshot) -> bool {
        let mut cache = held(&self.waiting.cache);
        if !self.open(under) {
            return false;
        }
        if cache.unseen.len() >= HELD {
            cache.unseen.clear();
        }
        let new = !cache.unseen.contains_key(session);
        cache.unseen.entry(session.to_owned()).or_default().insert(at(repo, number));
        new
    }

    /// One of them was seen, or is no longer waited for; true when the card stops saying so.
    pub(super) fn seen_after_all(&self, session: &str, repo: &str, number: i64) -> bool {
        let mut cache = held(&self.waiting.cache);
        let Some(unseen) = cache.unseen.get_mut(session) else { return false };
        unseen.remove(&at(repo, number));
        let none = unseen.is_empty();
        if none {
            cache.unseen.remove(session);
        }
        none
    }
}
