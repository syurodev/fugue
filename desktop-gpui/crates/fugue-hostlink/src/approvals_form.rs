//! The answer form of a question request and the answer it sends (FUG-418).
//!
//! The host sends every rule of a question as data (`QuestionForm`: its requirement, the size limit, the wording of the
//! limit and of a secret answer); this file carries them to the UI unchanged and invents none. Every host string is forced left
//! to right like the rest of a card (`ltr`). An unknown requirement reads as `Unanswerable`, so a rule this client does not
//! know can only offer the cancel action, never a guess.
//!
//! The answer: a plain reply (options and text) or, for a secret question, a saved secret's id or a one-time value that may be
//! saved to the vault. A one-time value is a `SecretText` (overwritten when dropped, never printed); every type here that can
//! hold one has a hand-written `Debug` that prints ids and counts only, and none derives `Clone`.

use std::sync::Arc;

use zeroize::Zeroize;

use super::approvals::{ltr, ltr_cut};
use super::client::HostClient;
use super::error::LinkError;
use super::methods::ANSWER_RPC;
use super::pb::interaction as pb;
use super::vault::{SecretScope, SecretText, Wipe, WipeOnDrop};

/// What the host says the request is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    Confirm,
    Question,
    Select,
    TeamProposal,
    /// A kind this client does not know: listed read-only, with no action or form, so nothing can answer it by guess.
    Unknown,
}

impl CardKind {
    pub fn of(name: &str) -> Self {
        match name {
            "question" => Self::Question,
            "select" => Self::Select,
            "team_proposal" => Self::TeamProposal,
            "confirm" => Self::Confirm,
            _ => Self::Unknown,
        }
    }
}

/// The submit rule of one question, as the host names it (see `QuestionForm` in the proto).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    OptionOrText,
    OptionsOrText,
    Text,
    Option,
    Options,
    Secret,
    Unanswerable,
}

impl Requirement {
    pub fn of(name: &str) -> Self {
        match name {
            "option_or_text" => Self::OptionOrText,
            "options_or_text" => Self::OptionsOrText,
            "text" => Self::Text,
            "option" => Self::Option,
            "options" => Self::Options,
            "secret" => Self::Secret,
            _ => Self::Unanswerable,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct QuestionOption {
    /// Raw: it goes back to `Answer` unchanged.
    pub id: String,
    pub label: Arc<str>,
    pub description: Arc<str>,
}

/// The wording and scope of a secret question's form.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretForm {
    pub requirement_text: Arc<str>,
    pub value_label: Arc<str>,
    pub value_placeholder: Arc<str>,
    pub save_label: Arc<str>,
    pub name_label: Arc<str>,
    pub name_placeholder: Arc<str>,
    pub scope_label: Arc<str>,
    pub scope_global_label: Arc<str>,
    pub scope_workspace_label: Arc<str>,
    /// Empty when the host does not know the session's workspace: the workspace scope is then off.
    pub workspace_id: String,
    pub enter_mode_label: Arc<str>,
    pub saved_mode_label: Arc<str>,
    pub no_saved_secrets_text: Arc<str>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct QuestionForm {
    pub question_id: String,
    pub header: Arc<str>,
    pub prompt: Arc<str>,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
    pub accepts_text: bool,
    pub secret: bool,
    pub max_text_bytes: usize,
    pub too_long_message: Arc<str>,
    pub text_placeholder: Arc<str>,
    pub requirement: Requirement,
    pub secret_form: Option<SecretForm>,
}

impl std::fmt::Debug for QuestionForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuestionForm")
            .field("question_id", &self.question_id)
            .field("requirement", &self.requirement)
            .finish_non_exhaustive()
    }
}

impl From<pb::QuestionForm> for QuestionForm {
    fn from(q: pb::QuestionForm) -> Self {
        let secret_form = q.secret_form.map(|s| SecretForm {
            requirement_text: ltr(&s.requirement_text),
            value_label: ltr(&s.value_label),
            value_placeholder: ltr(&s.value_placeholder),
            save_label: ltr(&s.save_label),
            name_label: ltr(&s.name_label),
            name_placeholder: ltr(&s.name_placeholder),
            scope_label: ltr(&s.scope_label),
            scope_global_label: ltr(&s.scope_global_label),
            scope_workspace_label: ltr(&s.scope_workspace_label),
            workspace_id: s.workspace_id,
            enter_mode_label: ltr(&s.enter_mode_label),
            saved_mode_label: ltr(&s.saved_mode_label),
            no_saved_secrets_text: ltr(&s.no_saved_secrets_text),
        });
        Self {
            question_id: q.question_id,
            header: ltr_cut(&q.header, q.header_truncated),
            prompt: ltr_cut(&q.prompt, q.prompt_truncated),
            options: q
                .options
                .into_iter()
                .map(|o| QuestionOption {
                    id: o.id,
                    label: ltr_cut(&o.label, o.label_truncated),
                    description: ltr_cut(&o.description, o.description_truncated),
                })
                .collect(),
            multi_select: q.multi_select,
            accepts_text: q.accepts_text,
            // A secret requirement without a form has no wording to draw, and a secret flag that disagrees with the requirement is
            // a rule this client cannot apply: neither can be answered.
            requirement: match Requirement::of(&q.requirement) {
                Requirement::Secret if secret_form.is_none() || !q.secret => Requirement::Unanswerable,
                other if q.secret && other != Requirement::Secret => Requirement::Unanswerable,
                other => other,
            },
            secret: q.secret,
            max_text_bytes: q.max_text_bytes as usize,
            too_long_message: ltr(&q.too_long_message),
            text_placeholder: ltr(&q.text_placeholder),
            secret_form,
        }
    }
}

/// Where a one-time secret is saved, when the user asks for it.
#[derive(Clone, PartialEq, Eq)]
pub struct SaveTarget {
    pub name: String,
    pub scope: SecretScope,
    /// The workspace id for the workspace scope; empty for global.
    pub scope_id: String,
}

/// The answer to a secret question.
pub enum SecretReply {
    /// A saved secret, by id: the host opens it and relays it.
    Saved { secret_id: String },
    /// A value typed once; overwritten when dropped.
    Direct { value: SecretText, save: Option<SaveTarget> },
}

pub struct QuestionReply {
    pub question_id: String,
    pub option_ids: Vec<String>,
    pub text: String,
    pub secret: Option<SecretReply>,
}

/// The answer to a question request: one reply per question, under a command id.
pub struct QuestionsSpec {
    pub command_id: String,
    pub incarnation: String,
    pub request_id: String,
    pub replies: Vec<QuestionReply>,
}

impl std::fmt::Debug for QuestionsSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuestionsSpec")
            .field("command_id", &self.command_id)
            .field("request_id", &self.request_id)
            .field("replies", &self.replies.len())
            .finish_non_exhaustive()
    }
}

/// What makes two answers "the same call": everything but the command id. Only an answer that holds no one-time secret has a key
/// (a one-time value is cleared after sending, so it is never repeated: the user types it again, and that is a new call).
#[derive(Clone, PartialEq, Eq)]
pub struct QuestionsKey {
    incarnation: String,
    request_id: String,
    replies: Vec<(String, Vec<String>, String, Option<String>)>,
}

impl std::fmt::Debug for QuestionsKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuestionsKey").field("request_id", &self.request_id).finish_non_exhaustive()
    }
}

impl QuestionsSpec {
    pub fn key(&self) -> Option<QuestionsKey> {
        let mut replies = Vec::with_capacity(self.replies.len());
        for r in &self.replies {
            let saved = match &r.secret {
                None => None,
                Some(SecretReply::Saved { secret_id }) => Some(secret_id.clone()),
                Some(SecretReply::Direct { .. }) => return None,
            };
            replies.push((r.question_id.clone(), r.option_ids.clone(), r.text.clone(), saved));
        }
        Some(QuestionsKey { incarnation: self.incarnation.clone(), request_id: self.request_id.clone(), replies })
    }

    /// The wire request. A one-time value moves into it (no copy); `AnswerGuard` overwrites it when the call ends.
    pub(crate) fn into_request(self) -> pb::AnswerRequest {
        let answers = self
            .replies
            .into_iter()
            .map(|r| {
                let mut a = pb::QuestionAnswer { question_id: r.question_id, option_ids: r.option_ids, text: r.text, ..Default::default() };
                match r.secret {
                    None => {}
                    Some(SecretReply::Saved { secret_id }) => a.secret_id = secret_id,
                    Some(SecretReply::Direct { value, save }) => {
                        a.secret_value = value.into_bytes();
                        if let Some(save) = save {
                            a.save_secret_name = save.name;
                            let workspace = save.scope == SecretScope::Workspace;
                            a.save_scope_kind = if workspace { "workspace" } else { "global" }.to_owned();
                            a.save_scope_id = if workspace { save.scope_id } else { String::new() };
                        }
                    }
                }
                a
            })
            .collect();
        pb::AnswerRequest {
            command_id: self.command_id,
            incarnation: self.incarnation,
            request_id: self.request_id,
            outcome: "answered".to_owned(),
            option_id: None,
            text: None,
            answers,
        }
    }
}

impl Wipe for pb::AnswerRequest {
    fn wipe(&mut self) {
        for a in &mut self.answers {
            a.secret_value.zeroize();
        }
    }
}

impl HostClient {
    /// Answers a question request. The request is overwritten when the call ends, also when its task is dropped midway.
    pub async fn answer_questions(&self, spec: QuestionsSpec) -> Result<(), LinkError> {
        let request = WipeOnDrop(spec.into_request());
        self.unary(&ANSWER_RPC, &request.0).await.map(|_| ())
    }
}

#[cfg(test)]
#[path = "approvals_form_tests.rs"]
mod tests;
