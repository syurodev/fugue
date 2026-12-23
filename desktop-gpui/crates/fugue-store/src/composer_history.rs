//! Prompt history and search (FUG-581), ported from `promptHistory.ts` and `promptLibraryModel.ts`: ↑ and ↓ walk the
//! session's earlier prompts, and only while the box is empty or still holds exactly the prompt that was recalled, so an
//! edit, a menu or an IME composition keeps the keys. Pure.

/// The most distinct earlier prompts that are listed.
pub const MAX_RECENT_PROMPTS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryKey {
    Up,
    Down,
}

/// What a walk has recalled. The default is nothing.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct History {
    /// The place in the prompts (oldest first) and the text it put in the box.
    at: Option<(usize, String)>,
}

impl History {
    /// Whether a key may be taken at all for a box holding `current`: cheap, so the prompts are gathered only then.
    pub fn owns(&self, current: &str) -> bool {
        current.is_empty() || self.at.as_ref().is_some_and(|(_, recalled)| recalled == current)
    }

    /// The new box text for `key` over `prompts` (oldest first), or `None` when the key is not the history's.
    pub fn step<S: AsRef<str>>(&mut self, prompts: &[S], key: HistoryKey, current: &str) -> Option<String> {
        if prompts.is_empty() || !self.owns(current) {
            return None;
        }
        // An emptied box starts again from the newest.
        if current.is_empty() {
            self.at = None;
        }
        let last = prompts.len() - 1;
        let index = match (key, self.at.as_ref().map(|(at, _)| (*at).min(last))) {
            (HistoryKey::Up, None) => last,
            (HistoryKey::Up, Some(at)) => at.saturating_sub(1),
            (HistoryKey::Down, None) => return None,
            (HistoryKey::Down, Some(at)) if at >= last => {
                self.at = None;
                return Some(String::new());
            }
            (HistoryKey::Down, Some(at)) => at + 1,
        };
        let text = prompts[index].as_ref().to_owned();
        self.at = Some((index, text.clone()));
        Some(text)
    }
}

/// The distinct prompts of `prompts` (oldest first), newest first, blank ones left out.
pub fn recent_prompts<S: AsRef<str>>(prompts: &[S]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    prompts
        .iter()
        .rev()
        .map(AsRef::as_ref)
        .filter(|p| !p.trim().is_empty() && seen.insert(*p))
        .take(MAX_RECENT_PROMPTS)
        .map(str::to_owned)
        .collect()
}

/// Every word of `query` is somewhere in `hay`, whatever the case.
pub fn matches_words(hay: &str, query: &str) -> bool {
    let hay = hay.to_lowercase();
    query.split_whitespace().all(|word| hay.contains(&word.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROMPTS: [&str; 3] = ["one", "two", "three"];

    #[test]
    fn up_walks_back_and_down_walks_forward_to_an_empty_box() {
        let mut h = History::default();
        assert_eq!(h.step(&PROMPTS, HistoryKey::Up, ""), Some("three".into()));
        assert_eq!(h.step(&PROMPTS, HistoryKey::Up, "three"), Some("two".into()));
        assert_eq!(h.step(&PROMPTS, HistoryKey::Up, "two"), Some("one".into()));
        assert_eq!(h.step(&PROMPTS, HistoryKey::Up, "one"), Some("one".into()), "stops at the oldest");
        assert_eq!(h.step(&PROMPTS, HistoryKey::Down, "one"), Some("two".into()));
        assert_eq!(h.step(&PROMPTS, HistoryKey::Down, "two"), Some("three".into()));
        assert_eq!(h.step(&PROMPTS, HistoryKey::Down, "three"), Some(String::new()));
        assert_eq!(h.step(&PROMPTS, HistoryKey::Down, ""), None, "nothing is recalled any more");
    }

    #[test]
    fn a_typed_or_edited_box_keeps_the_keys() {
        let mut h = History::default();
        assert_eq!(h.step(&PROMPTS, HistoryKey::Up, "draft"), None);
        assert_eq!(h.step(&PROMPTS, HistoryKey::Down, ""), None);
        h.step(&PROMPTS, HistoryKey::Up, "");
        assert_eq!(h.step(&PROMPTS, HistoryKey::Up, "three!"), None);
        assert!(!h.owns("three!"));
        assert_eq!(h.step(&PROMPTS, HistoryKey::Up, ""), Some("three".into()), "an emptied box starts from the newest");
        assert_eq!(h.step::<&str>(&[], HistoryKey::Up, ""), None);
    }

    #[test]
    fn a_shorter_list_than_the_one_walked_is_not_read_past_its_end() {
        let mut h = History::default();
        h.step(&PROMPTS, HistoryKey::Up, "");
        assert_eq!(h.step(&["only"], HistoryKey::Up, "three"), Some("only".into()));
    }

    #[test]
    fn recent_prompts_are_newest_first_distinct_and_bounded() {
        assert_eq!(recent_prompts(&["a", " ", "b", "a"]), ["a", "b"]);
        let many: Vec<String> = (0..300).map(|i| i.to_string()).collect();
        let recent = recent_prompts(&many);
        assert_eq!((recent.len(), recent[0].as_str()), (MAX_RECENT_PROMPTS, "299"));
    }

    #[test]
    fn a_search_wants_every_word_in_any_case() {
        assert!(matches_words("Chạy lại TEST hỏng", "test chạy"));
        assert!(!matches_words("run tests", "run build"));
        assert!(matches_words("anything", "  "));
    }
}
