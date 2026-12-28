//! What the store holds for the one open pull request card (FUG-685). No GPUI and no call: each transition returns
//! the command to send, so every rule is a plain test.
//!
//! Nothing is read while no card is open. Opening asks with `refresh`, so the host reads what is old with `gh`; a
//! topic signal then reads again without it, one call at a time. A failed read keeps what was answered before.

use std::collections::HashMap;

use fugue_hostlink::{RpcFailure, SessionPulls, TreeCommand};

/// The open card's session and what is known of it.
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
    open: Option<OpenPulls>,
    /// The demo has no host: its answers are given.
    demo: Option<HashMap<String, SessionPulls>>,
}

impl PullsState {
    pub(crate) fn demo(answers: HashMap<String, SessionPulls>) -> Self {
        Self { open: None, demo: Some(answers) }
    }

    pub fn current(&self) -> Option<&OpenPulls> {
        self.open.as_ref()
    }

    pub(crate) fn open(&mut self, session_id: &str) -> Option<TreeCommand> {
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
        self.open = Some(open);
        command
    }

    pub(crate) fn close(&mut self) {
        self.open = None;
    }

    /// Something about the sessions moved: what the open card shows may have.
    pub(crate) fn signal(&mut self) -> Option<TreeCommand> {
        if self.demo.is_some() {
            return None;
        }
        let open = self.open.as_mut()?;
        if std::mem::replace(&mut open.in_flight, true) {
            open.dirty = true;
            return None;
        }
        Some(TreeCommand::Pulls { session_id: open.session_id.clone(), refresh: false })
    }

    /// An answer of another session, or older than the one shown, is dropped.
    pub(crate) fn answered(&mut self, seq: u64, session_id: &str, result: Result<SessionPulls, RpcFailure>) -> Option<TreeCommand> {
        let open = self.open.as_mut().filter(|open| open.session_id == session_id && seq > open.seq)?;
        open.seq = seq;
        open.in_flight = false;
        open.failed = result.is_err();
        if let Ok(answer) = result {
            open.answer = Some(answer);
        }
        if std::mem::take(&mut open.dirty) {
            return self.signal();
        }
        None
    }

    /// A new connection: nothing sent before it will answer.
    pub(crate) fn reconnected(&mut self) {
        if let Some(open) = &mut self.open {
            open.in_flight = false;
            open.dirty = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use fugue_hostlink::PullRequest;

    use super::*;

    fn answer(number: u32) -> SessionPulls {
        SessionPulls { pulls: vec![PullRequest { repo: "o/r".into(), number, ..Default::default() }], ..Default::default() }
    }

    fn numbers(state: &PullsState) -> Vec<u32> {
        state.current().and_then(|open| open.answer.as_ref()).map(|a| a.pulls.iter().map(|p| p.number).collect()).unwrap_or_default()
    }

    fn refresh(command: Option<TreeCommand>) -> Option<bool> {
        match command {
            Some(TreeCommand::Pulls { refresh, .. }) => Some(refresh),
            _ => None,
        }
    }

    #[test]
    fn nothing_is_asked_without_an_open_card() {
        let mut state = PullsState::default();
        assert_eq!(refresh(state.signal()), None);
        state.open("a");
        state.close();
        assert_eq!(refresh(state.signal()), None);
    }

    #[test]
    fn opening_refreshes_and_signals_read_one_at_a_time_without_it() {
        let mut state = PullsState::default();
        assert_eq!(refresh(state.open("a")), Some(true));
        assert_eq!(refresh(state.signal()), None);
        assert_eq!(refresh(state.signal()), None);
        assert_eq!(refresh(state.answered(1, "a", Ok(answer(1)))), Some(false));
        assert_eq!(refresh(state.answered(2, "a", Ok(answer(1)))), None);
        assert_eq!(refresh(state.signal()), Some(false));
    }

    #[test]
    fn a_late_or_foreign_answer_is_dropped_and_a_failure_keeps_the_last() {
        let mut state = PullsState::default();
        state.open("a");
        state.answered(5, "a", Ok(answer(1)));
        state.answered(4, "a", Ok(answer(2)));
        state.answered(6, "b", Ok(answer(3)));
        assert_eq!(numbers(&state), [1]);
        state.answered(7, "a", Err(RpcFailure { code: "unavailable".into() }));
        assert_eq!(numbers(&state), [1]);
        assert!(state.current().is_some_and(|open| open.failed));
    }

    #[test]
    fn a_new_connection_does_not_wait_for_the_old_call() {
        let mut state = PullsState::default();
        state.open("a");
        state.reconnected();
        assert_eq!(refresh(state.signal()), Some(false));
    }
}
