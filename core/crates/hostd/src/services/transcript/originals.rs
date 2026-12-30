//! The originals of the images of running turns: the vendor may ask for one before the row of its
//! message is written.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The images held for one session: those of a turn and of the messages steered into it.
const HELD: usize = 20;
const HELD_BYTES: usize = 50 << 20;

type Held = VecDeque<(String, Arc<Vec<u8>>)>;

/// The originals of running turns, by session. They go when the turn ends or the vault locks.
#[derive(Default)]
pub(crate) struct Originals(Mutex<HashMap<String, Held>>);

impl Originals {
    fn held(&self) -> MutexGuard<'_, HashMap<String, Held>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds `images` for `session`; past the bound the oldest go. Answers the ids that were not
    /// held before, which are the ones to remove if the message is refused.
    pub(crate) fn put<'a>(&self, session: &str, images: impl Iterator<Item = (&'a str, &'a Arc<Vec<u8>>)>) -> Vec<String> {
        let mut added = Vec::new();
        let mut all = self.held();
        for (id, data) in images {
            let held = all.entry(session.to_owned()).or_default();
            let before = held.len();
            held.retain(|(of, _)| of != id);
            if held.len() == before {
                added.push(id.to_owned());
            }
            held.push_back((id.to_owned(), Arc::clone(data)));
            while held.len() > HELD || held.iter().map(|(_, data)| data.len()).sum::<usize>() > HELD_BYTES {
                held.pop_front();
            }
        }
        added
    }

    pub(crate) fn remove(&self, session: &str, ids: &[String]) {
        if let Some(held) = self.held().get_mut(session) {
            held.retain(|(of, _)| !ids.contains(of));
        }
    }

    pub(crate) fn get(&self, session: &str, id: &str) -> Option<Arc<Vec<u8>>> {
        self.held().get(session)?.iter().find(|(of, _)| of == id).map(|(_, data)| Arc::clone(data))
    }

    pub(crate) fn clear(&self, session: &str) {
        self.held().remove(session);
    }

    /// Everything goes: the vault locked.
    pub(crate) fn forget(&self) {
        self.held().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_held_is_bounded_and_goes_with_the_turn() {
        let held = Originals::default();
        let ids: Vec<String> = (0..HELD + 1).map(|at| format!("img-{at}")).collect();
        let data = Arc::new(vec![0_u8; 8]);
        held.put("s", ids.iter().map(|id| (id.as_str(), &data)));
        assert!(held.get("s", "img-0").is_none() && held.get("s", "img-1").is_some());
        let large = Arc::new(vec![0_u8; HELD_BYTES]);
        held.put("s", [("img-large", &large)].into_iter());
        assert!(held.get("s", "img-1").is_none() && held.get("s", "img-large").is_some());
        assert!(held.get("other", "img-large").is_none());
        held.clear("s");
        assert!(held.get("s", "img-large").is_none());
    }
}
