//! What the pull request card shows (FUG-685): the last answer about its session, kept while the card closes, so that
//! it does not fade out as something else. And the branch and folder line, cut to one line.

use fugue_store::{OpenPulls, SessionPulls};

#[derive(Default)]
pub(crate) struct Shown {
    pub(crate) answer: Option<SessionPulls>,
    /// The newest read failed.
    pub(crate) failed: bool,
}

impl Shown {
    /// Takes what the store holds while the card is open; a closing card keeps what it had.
    pub(crate) fn follow(&mut self, card_open: bool, session: &str, current: Option<&OpenPulls>) {
        if !card_open {
            return;
        }
        let current = current.filter(|open| open.session_id == session);
        self.answer = current.and_then(|open| open.answer.clone());
        self.failed = current.is_some_and(|open| open.failed);
    }
}

/// Whether the card has anything to say of an answer: requests, hidden ones, or how to get them.
pub(crate) fn says_something(answer: &SessionPulls) -> bool {
    !answer.pulls.is_empty() || answer.hidden > 0 || !answer.reader_hint.is_empty()
}

/// `text` in at most `max` characters, cut in the middle: the start says what kind of name it is, the end which.
pub(crate) fn middle_cut(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let kept = max.saturating_sub(1);
    let head: String = text.chars().take(kept / 2).collect();
    let tail: String = text.chars().skip(count - (kept - kept / 2)).collect();
    format!("{head}\u{2026}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closing_card_keeps_the_answer_it_showed() {
        let mut open = OpenPulls::default();
        open.session_id = "s".to_owned();
        open.answer = Some(SessionPulls { reader_hint: "hint".to_owned(), ..SessionPulls::default() });
        let mut shown = Shown::default();
        shown.follow(true, "s", Some(&open));
        // Closing: the store has already let go of it.
        shown.follow(false, "s", None);
        assert_eq!(shown.answer.as_ref().map(|answer| answer.reader_hint.as_str()), Some("hint"));
        // Open on a session the store holds nothing of: nothing of another is shown.
        shown.follow(true, "t", Some(&open));
        assert!(shown.answer.is_none());
    }

    #[test]
    fn an_answer_with_only_a_hint_is_said() {
        let hint = SessionPulls { reader_hint: "hint".to_owned(), ..SessionPulls::default() };
        assert!(says_something(&hint));
        assert!(says_something(&SessionPulls { hidden: 1, ..SessionPulls::default() }));
        assert!(!says_something(&SessionPulls::default()));
    }

    #[test]
    fn a_long_line_is_cut_in_the_middle() {
        assert_eq!(middle_cut("feat/x", 10), "feat/x");
        assert_eq!(middle_cut("fugue/task/0198c2f4-7a10", 11), "fugue\u{2026}-7a10");
        assert_eq!(middle_cut("ab", 1), "\u{2026}");
    }
}
