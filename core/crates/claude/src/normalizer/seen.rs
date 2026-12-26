//! The ids the CLI has asked under. An answer names its request by the id alone, so an id is
//! taken once: none is forgotten, and no second request is remembered over the first.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};

/// The most ids of one process. Beyond them every new request is refused.
const MAX_SEEN: usize = 1 << 16;

/// Why an id is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Taken {
    /// A request came under it before.
    Before,
    /// No further id is remembered.
    Full,
}

impl Taken {
    /// What the notice of the refused request calls it.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Before => "control_request/reused_id",
            Self::Full => "control_request/too_many_ids",
        }
    }
}

/// Keyed hashes of the ids, so that the memory is the same whatever the ids are. Two ids that
/// collide read as one, which only refuses.
#[derive(Default)]
pub(super) struct Seen {
    hasher: RandomState,
    /// Whether a request came again under the id.
    ids: HashMap<u64, bool>,
}

impl Seen {
    /// Takes `id` for a new request: not one that was taken, and none once full.
    pub(super) fn take(&mut self, id: &str) -> Result<(), Taken> {
        let key = self.hasher.hash_one(id);
        if let Some(again) = self.ids.get_mut(&key) {
            *again = true;
            return Err(Taken::Before);
        }
        if self.ids.len() >= MAX_SEEN {
            return Err(Taken::Full);
        }
        self.ids.insert(key, false);
        Ok(())
    }

    /// Whether an answer under `id` could be for more than one request.
    pub(super) fn again(&self, id: &str) -> bool {
        self.ids.get(&self.hasher.hash_one(id)) == Some(&true)
    }
}

#[cfg(test)]
mod tests {
    use super::{Seen, Taken, MAX_SEEN};

    #[test]
    fn an_id_is_taken_once_and_a_full_memory_takes_none() {
        let mut seen = Seen::default();
        assert_eq!(seen.take("first"), Ok(()));
        assert!(!seen.again("first"));
        for at in 1..MAX_SEEN {
            assert_eq!(seen.take(&at.to_string()), Ok(()));
        }
        assert_eq!(seen.take("one-more"), Err(Taken::Full));
        assert!(!seen.again("one-more"));
        // Nothing was forgotten to make room.
        assert_eq!(seen.take("first"), Err(Taken::Before));
        assert!(seen.again("first"));
        // The two refusals are told apart.
        assert_ne!(Taken::Before.label(), Taken::Full.label());
    }
}
