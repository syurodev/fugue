//! When the user last pressed each thing that opens, by its key (FUG-637). Kept beside the open state, not in an
//! element, because a virtual list drops an element's state when the row scrolls away. A view plays a motion only for
//! a key pressed a moment ago, so what the host opens by itself, or a list shown again, is drawn as it ends up. What
//! the host closes by itself counts as pressed too, so that it is seen to leave (`rows_keep.rs`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// When a key was last pressed, and how long that was after the press before it.
pub type Press = (Instant, Option<Duration>);

#[derive(Default)]
pub(crate) struct Presses(HashMap<String, Press>);

impl Presses {
    pub(crate) fn press(&mut self, key: &str, now: Instant) {
        let before = self.0.get(key).map(|(at, _)| now.saturating_duration_since(*at));
        self.0.insert(key.to_owned(), (now, before));
    }

    pub(crate) fn get(&self, key: &str) -> Option<Press> {
        self.0.get(key).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_remembers_how_long_after_the_last_one_it_came_and_other_keys_stay_untouched() {
        let (mut presses, start) = (Presses::default(), Instant::now());
        presses.press("a", start);
        assert_eq!(presses.get("a"), Some((start, None)));
        let later = start + Duration::from_millis(40);
        presses.press("a", later);
        assert_eq!(presses.get("a"), Some((later, Some(Duration::from_millis(40)))));
        assert_eq!(presses.get("b"), None);
    }
}
