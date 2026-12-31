//! What the store holds about pull requests: for the open cards, one a window (FUG-685), and for the shown sessions
//! whose transcript names one (FUG-717). No GPUI and no call: each transition returns the commands to send, so every
//! rule is a plain test.
//!
//! Nothing is read while no card is open and no shown transcript has such a row. Opening a card asks with `refresh`, so
//! the host reads what is old with `gh`; a topic signal then reads again without it, one call at a time for a card. A
//! failed read keeps what was answered before.
//!
//! A transcript is read for once, with `refresh`. It is read again, without it, only when the session's row in the tree
//! says its pull requests moved, and it takes the answers a card gets for its session.

use std::collections::HashMap;

use fugue_hostlink::{PullState, RpcFailure, SessionPulls, TreeCommand};

use crate::shown_union::WindowKey;

/// An open card's session and what is known of it.
#[derive(Debug, Default)]
pub struct OpenPulls {
    pub session_id: String,
    /// `None` until the host first answers.
    pub answer: Option<SessionPulls>,
    /// The newest read failed.
    pub failed: bool,
    seq: u64,
    in_flight: bool,
    dirty: bool,
}

#[derive(Debug, Default)]
pub struct PullsState {
    open: HashMap<WindowKey, OpenPulls>,
    /// The demo has no host: its answers are given.
    demo: Option<HashMap<String, SessionPulls>>,
    /// The shown sessions whose transcript names a pull request.
    rows: HashMap<String, RowRead>,
}

/// What a session's row in the tree says of its pull requests: how many, and the state that sums them up.
pub(crate) type Summary = (u32, PullState);

#[derive(Debug, Default)]
struct RowRead {
    read: OpenPulls,
    /// The tree's summary as it stood when the session was last asked about.
    summary: Option<Summary>,
}

impl PullsState {
    pub(crate) fn demo(answers: HashMap<String, SessionPulls>) -> Self {
        Self { open: HashMap::new(), demo: Some(answers), rows: HashMap::new() }
    }

    /// The card of `window`.
    pub fn current(&self, window: WindowKey) -> Option<&OpenPulls> {
        self.open.get(&window)
    }

    pub(crate) fn open(&mut self, window: WindowKey, session_id: &str) -> Option<TreeCommand> {
        let mut open = OpenPulls { session_id: session_id.to_owned(), ..OpenPulls::default() };
        let command = match &self.demo {
            Some(answers) => {
                open.answer = Some(answers.get(session_id).cloned().unwrap_or_default());
                None
            }
            None => {
                open.in_flight = true;
                Some(TreeCommand::Pulls { session_id: session_id.to_owned(), refresh: true })
            }
        };
        self.open.insert(window, open);
        command
    }

    pub(crate) fn close(&mut self, window: WindowKey) {
        self.open.remove(&window);
    }

    /// Whether this session's transcript has been read for. One the locked vault answered has not.
    pub(crate) fn has_rows(&self, session_id: &str) -> bool {
        self.rows.get(session_id).is_some_and(|row| !row.read.answer.as_ref().is_some_and(|a| a.vault_locked))
    }

    /// A shown transcript names a pull request: the read to make, unless it was made. The demo makes none.
    pub(crate) fn want_rows(&mut self, session_id: &str, summary: Option<Summary>) -> Option<TreeCommand> {
        if self.demo.is_some() || self.has_rows(session_id) {
            return None;
        }
        let read = OpenPulls { session_id: session_id.to_owned(), in_flight: true, ..OpenPulls::default() };
        self.rows.insert(session_id.to_owned(), RowRead { read, summary });
        Some(TreeCommand::Pulls { session_id: session_id.to_owned(), refresh: true })
    }

    /// The tree was read: the sessions whose summary is not the one they were read at are read again. A session the
    /// tree does not list says nothing.
    pub(crate) fn rows_moved(&mut self, summary_of: impl Fn(&str) -> Option<Summary>) -> Vec<TreeCommand> {
        let moved = self.rows.iter_mut().filter_map(|(id, row)| {
            let now = summary_of(id)?;
            (row.summary.replace(now) != Some(now)).then(|| read_again(&mut row.read)).flatten()
        });
        moved.collect()
    }

    /// What is known for a session's transcript.
    pub(crate) fn rows_answer(&self, session_id: &str) -> Option<&SessionPulls> {
        self.rows.get(session_id).and_then(|row| row.read.answer.as_ref())
    }

    /// The sessions no window shows any more are forgotten: showing one again reads it again.
    pub(crate) fn keep_rows(&mut self, shown: &[String]) {
        self.rows.retain(|id, _| shown.contains(id));
    }

    /// Something about the sessions moved: what the open cards show may have.
    pub(crate) fn signal(&mut self) -> Vec<TreeCommand> {
        if self.demo.is_some() {
            return Vec::new();
        }
        self.open.values_mut().filter_map(read_again).collect()
    }

    /// The answer goes to every card and transcript of its session; one older than the shown one is dropped.
    pub(crate) fn answered(&mut self, seq: u64, session_id: &str, result: Result<SessionPulls, RpcFailure>) -> Vec<TreeCommand> {
        let mut commands = Vec::new();
        let readers = self.open.values_mut().chain(self.rows.values_mut().map(|row| &mut row.read));
        for open in readers.filter(|open| open.session_id == session_id && seq > open.seq) {
            open.seq = seq;
            open.in_flight = false;
            open.failed = result.is_err();
            if let Ok(answer) = &result {
                open.answer = Some(answer.clone());
            }
            if std::mem::take(&mut open.dirty) {
                commands.extend(read_again(open));
            }
        }
        commands
    }

    /// A new connection: nothing sent before it will answer.
    pub(crate) fn reconnected(&mut self) {
        for open in self.open.values_mut() {
            open.in_flight = false;
            open.dirty = false;
        }
        // The rows are read again when the transcripts are.
        self.rows.clear();
    }
}

/// The read of one card, unless one is on its way: then it is made after that one.
fn read_again(open: &mut OpenPulls) -> Option<TreeCommand> {
    if std::mem::replace(&mut open.in_flight, true) {
        open.dirty = true;
        return None;
    }
    Some(TreeCommand::Pulls { session_id: open.session_id.clone(), refresh: false })
}

#[cfg(test)]
mod tests {
    use fugue_hostlink::PullRequest;

    use super::*;

    fn answer(number: u32) -> SessionPulls {
        SessionPulls { pulls: vec![PullRequest { repo: "o/r".into(), number, ..Default::default() }], ..Default::default() }
    }

    fn window(of: u64) -> WindowKey {
        WindowKey::new(of)
    }

    fn numbers(state: &PullsState) -> Vec<u32> {
        numbers_of(state, 1)
    }

    fn numbers_of(state: &PullsState, of: u64) -> Vec<u32> {
        state
            .current(window(of))
            .and_then(|open| open.answer.as_ref())
            .map(|a| a.pulls.iter().map(|p| p.number).collect())
            .unwrap_or_default()
    }

    fn refresh(command: impl IntoIterator<Item = TreeCommand>) -> Option<bool> {
        match command.into_iter().next() {
            Some(TreeCommand::Pulls { refresh, .. }) => Some(refresh),
            _ => None,
        }
    }

    #[test]
    fn nothing_is_asked_without_an_open_card() {
        let mut state = PullsState::default();
        assert_eq!(refresh(state.signal()), None);
        state.open(window(1), "a");
        state.close(window(1));
        assert_eq!(refresh(state.signal()), None);
    }

    #[test]
    fn opening_refreshes_and_signals_read_one_at_a_time_without_it() {
        let mut state = PullsState::default();
        assert_eq!(refresh(state.open(window(1), "a")), Some(true));
        assert_eq!(refresh(state.signal()), None);
        assert_eq!(refresh(state.signal()), None);
        assert_eq!(refresh(state.answered(1, "a", Ok(answer(1)))), Some(false));
        assert_eq!(refresh(state.answered(2, "a", Ok(answer(1)))), None);
        assert_eq!(refresh(state.signal()), Some(false));
    }

    #[test]
    fn a_late_or_foreign_answer_is_dropped_and_a_failure_keeps_the_last() {
        let mut state = PullsState::default();
        state.open(window(1), "a");
        state.answered(5, "a", Ok(answer(1)));
        state.answered(4, "a", Ok(answer(2)));
        state.answered(6, "b", Ok(answer(3)));
        assert_eq!(numbers(&state), [1]);
        state.answered(7, "a", Err(RpcFailure { code: "unavailable".into() }));
        assert_eq!(numbers(&state), [1]);
        assert!(state.current(window(1)).is_some_and(|open| open.failed));
    }

    #[test]
    fn a_transcript_is_read_for_once_and_again_only_when_the_tree_says_its_requests_moved() {
        let mut state = PullsState::default();
        let at = |summary: Summary| move |_: &str| Some(summary);
        assert_eq!(refresh(state.want_rows("a", Some((1, PullState::Unknown)))), Some(true));
        assert_eq!(refresh(state.want_rows("a", None)), None);
        state.answered(1, "a", Ok(answer(1)));
        assert_eq!(refresh(state.signal()), None, "a signal alone reads nothing");
        assert_eq!(refresh(state.rows_moved(at((1, PullState::Unknown)))), None);
        assert_eq!(refresh(state.rows_moved(|_| None)), None);
        assert_eq!(refresh(state.rows_moved(at((1, PullState::Merged)))), Some(false));
        assert_eq!(state.rows_answer("a").map(|a| a.pulls.len()), Some(1));
        state.keep_rows(&[]);
        assert!(state.rows_answer("a").is_none());
        assert_eq!(refresh(state.want_rows("a", None)), Some(true));
    }

    #[test]
    fn a_cards_answer_reaches_the_transcript_and_a_locked_answer_is_asked_again() {
        let mut state = PullsState::default();
        state.want_rows("a", None);
        state.open(window(1), "a");
        state.answered(2, "a", Ok(answer(7)));
        assert_eq!(state.rows_answer("a").map(|a| a.pulls[0].number), Some(7));
        state.answered(3, "a", Ok(SessionPulls { vault_locked: true, ..Default::default() }));
        assert!(!state.has_rows("a"));
        assert_eq!(refresh(state.want_rows("a", None)), Some(true));
    }

    #[test]
    fn a_new_connection_does_not_wait_for_the_old_call() {
        let mut state = PullsState::default();
        state.open(window(1), "a");
        state.reconnected();
        assert_eq!(refresh(state.signal()), Some(false));
    }

    #[test]
    fn the_card_of_one_window_neither_replaces_nor_closes_anothers() {
        let mut state = PullsState::default();
        state.open(window(1), "a");
        state.open(window(2), "b");
        state.answered(1, "a", Ok(answer(1)));
        state.answered(2, "b", Ok(answer(2)));
        assert_eq!((numbers_of(&state, 1), numbers_of(&state, 2)), (vec![1], vec![2]));
        state.close(window(2));
        assert_eq!(numbers_of(&state, 1), [1]);
        assert_eq!(refresh(state.signal()), Some(false));
        state.open(window(2), "a");
        state.answered(3, "a", Ok(answer(3)));
        assert_eq!((numbers_of(&state, 1), numbers_of(&state, 2)), (vec![3], vec![3]));
    }
}
