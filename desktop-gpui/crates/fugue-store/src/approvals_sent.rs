//! What the approvals state keeps of an answer it sent (FUG-416), so a repeat of the same call reuses its command id.

use fugue_hostlink::{AnswerSpec, QuestionsKey};

/// An answer on its way: its command id, and what makes it the same call as another (`None`: it is never repeated).
#[derive(Clone, Debug)]
pub(crate) struct Sent {
    pub(crate) command_id: String,
    pub(crate) key: Option<Key>,
}

/// What makes two answers the same call: everything but the command id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Click { request_id: String, incarnation: String, outcome: String, option_id: Option<String> },
    Form(QuestionsKey),
}

impl Key {
    pub(crate) fn of(spec: &AnswerSpec) -> Self {
        Self::Click {
            request_id: spec.request_id.clone(),
            incarnation: spec.incarnation.clone(),
            outcome: spec.outcome.clone(),
            option_id: spec.option_id.clone(),
        }
    }
}
