//! The ids the CLI has asked under. An answer names its request by the id alone, so an id is
//! taken once: none is forgotten, and no second request is remembered over the first.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};

/// The most ids of one process. Beyond them every new request is refused.
const MAX_SEEN: usize = 1 << 16;

/// Keyed hashes of the ids, so that the memory is the same whatever the ids are. Two ids that
/// collide read as one, which only refuses.
#[derive(Default)]
pub(super) struct Seen {
    hasher: RandomState,
    /// Whether a request came again under the id.
    ids: HashMap<u64, bool>,
}

impl Seen {
    /// Takes `id` for a new request. `false` for one that was taken, and for any once full.
    pub(super) fn take(&mut self, id: &str) -> bool {
        let key = self.hasher.hash_one(id);
        if let Some(again) = self.ids.get_mut(&key) {
            *again = true;
            return false;
        }
        let room = self.ids.len() < MAX_SEEN;
        if room {
            self.ids.insert(key, false);
        }
        room
    }

    /// Whether an answer under `id` could be for more than one request.
    pub(super) fn again(&self, id: &str) -> bool {
        self.ids.get(&self.hasher.hash_one(id)) == Some(&true)
    }
}

#[cfg(test)]
mod tests {
    use super::{Seen, MAX_SEEN};

    #[test]
    fn an_id_is_taken_once_and_a_full_memory_takes_none() {
        let mut seen = Seen::default();
        assert!(seen.take("first") && !seen.again("first"));
        for at in 1..MAX_SEEN {
            assert!(seen.take(&at.to_string()));
        }
        assert!(!seen.take("one-more") && !seen.again("one-more"));
        // Nothing was forgotten to make room.
        assert!(!seen.take("first") && seen.again("first"));
    }
}
