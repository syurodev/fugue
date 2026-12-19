//! Approvals over the Host API (FUG-416): the plain values the UI receives from `InteractionService.ListPending`, the two
//! typed calls (`ListPending`, `Answer`) and the redacted `Debug` of the messages that carry a command, a summary or a
//! full input.
//!
//! The host decides how a request is shown and answered (FUG-415): the card's wording, risk, actions and preview arrive
//! ready. Nothing here classifies a risk or words an answer. Two things are kept out of the plain values on purpose: the raw
//! `summary` and `detail` fields (a card never draws them; `detail` is read once, when the card says it is the full input,
//! and is not kept otherwise) and the question lists (answering a question is the Inbox's job).

use super::client::HostClient;
use super::error::LinkError;
use super::methods::{ANSWER_RPC, LIST_PENDING_RPC};
use super::pb::interaction as pb;

/// The colour family the host names for a risk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiskTone {
    Info,
    Warning,
    Danger,
}

/// How an action is drawn, as the host orders it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emphasis {
    Primary,
    Secondary,
    Bordered,
    Danger,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Risk {
    pub label: String,
    pub tone: RiskTone,
    pub careful: bool,
}

/// One answer button. `outcome` and `option_id` are sent to `Answer` exactly as they are here.
#[derive(Clone, PartialEq, Eq)]
pub struct CardAction {
    pub id: String,
    pub label: String,
    pub outcome: String,
    pub option_id: Option<String>,
    pub emphasis: Emphasis,
    /// The tooltip: the scope a session grant covers, or the vendor's own wording.
    pub explanation: String,
}

/// What the card shows of the input: the host's escaped text, and the whole input behind "Show full" when there is one.
#[derive(Clone, PartialEq, Eq)]
pub struct Preview {
    pub text: String,
    pub language: String,
    /// The text behind "Show full", already chosen by `full_input_of`; `None` means no button.
    pub full: Option<String>,
    pub hidden_field_count: u32,
    pub has_hidden_characters: bool,
    pub text_truncated: bool,
    pub full_truncated: bool,
}

/// The text "Show full" shows, or `None` when there is none to show. The host's `full_input` when it sent one; the raw
/// `detail` only when the host says the input equals it byte for byte; never `detail` in the place of an input the host
/// dropped to keep the answer small (`full_input_omitted`), because `detail` is not escaped.
pub fn full_input_of(preview: &pb::CardPreview, detail: &str) -> Option<String> {
    if preview.full_input_omitted {
        return None;
    }
    if preview.full_input_is_detail {
        return (!detail.is_empty()).then(|| detail.to_owned());
    }
    (!preview.full_input.is_empty()).then(|| preview.full_input.clone())
}

#[derive(Clone, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    pub worker_label: String,
    pub summary: String,
    pub summary_truncated: bool,
    /// The wording of a question or select request; empty for a confirm request.
    pub prompt: String,
    pub prompt_truncated: bool,
    pub risk: Risk,
    pub actions: Vec<CardAction>,
    pub preview: Preview,
}

/// One pending request, as much of it as a card draws and an answer needs.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    pub request_id: String,
    pub incarnation: String,
    pub session_id: String,
    pub card: Card,
}

impl Request {
    /// A question or select request has no actions: it is drawn as a read-only row.
    pub fn is_read_only(&self) -> bool {
        self.card.actions.is_empty()
    }
}

/// The host's snapshot of every pending request.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Pending {
    pub requests: Vec<Request>,
}

fn tone(name: &str) -> RiskTone {
    match name {
        "danger" => RiskTone::Danger,
        "warning" => RiskTone::Warning,
        _ => RiskTone::Info,
    }
}

fn emphasis(name: &str) -> Emphasis {
    match name {
        "primary" => Emphasis::Primary,
        "bordered" => Emphasis::Bordered,
        "danger" => Emphasis::Danger,
        _ => Emphasis::Secondary,
    }
}

impl From<pb::PendingRequest> for Request {
    fn from(r: pb::PendingRequest) -> Self {
        let card = r.card.unwrap_or_default();
        let preview = card.preview.unwrap_or_default();
        let risk = card.risk.unwrap_or_default();
        let full = full_input_of(&preview, &r.detail);
        Self {
            request_id: r.request_id,
            incarnation: r.incarnation,
            session_id: r.session_id,
            card: Card {
                title: card.title,
                worker_label: card.worker_label,
                summary: card.summary,
                summary_truncated: card.summary_truncated,
                prompt: card.prompt,
                prompt_truncated: card.prompt_truncated,
                risk: Risk { label: risk.label, tone: tone(&risk.tone), careful: risk.careful },
                actions: card
                    .actions
                    .into_iter()
                    .map(|a| CardAction {
                        id: a.id,
                        label: a.label,
                        emphasis: emphasis(&a.emphasis),
                        outcome: a.outcome,
                        option_id: a.option_id,
                        explanation: a.explanation,
                    })
                    .collect(),
                preview: Preview {
                    text: preview.text,
                    language: preview.language,
                    full,
                    hidden_field_count: preview.hidden_field_count,
                    has_hidden_characters: preview.has_hidden_characters,
                    text_truncated: preview.text_truncated,
                    full_truncated: preview.full_input_truncated,
                },
            },
        }
    }
}

impl From<pb::ListPendingResponse> for Pending {
    fn from(r: pb::ListPendingResponse) -> Self {
        Self { requests: r.requests.into_iter().map(Into::into).collect() }
    }
}

/// What an answer sends: the action's outcome and option id unchanged, under a command id.
#[derive(Clone, PartialEq, Eq)]
pub struct AnswerSpec {
    pub command_id: String,
    pub incarnation: String,
    pub request_id: String,
    pub outcome: String,
    pub option_id: Option<String>,
}

// A command, a summary, a prompt or a full input is the user's or a model's text: it must not reach a log, even by a stray
// `{:?}`. These print sizes and ids only. The generated messages that hold them have the same (see `build.rs`).
macro_rules! redacted {
    ($ty:ty, $name:literal, |$s:ident, $f:ident| $body:expr) => {
        impl std::fmt::Debug for $ty {
            fn fmt(&self, $f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let $s = self;
                $body
            }
        }
    };
}
redacted!(Preview, "Preview", |s, f| f
    .debug_struct("Preview")
    .field("text_bytes", &s.text.len())
    .field("has_full", &s.full.is_some())
    .field("has_hidden_characters", &s.has_hidden_characters)
    .finish_non_exhaustive());
redacted!(Card, "Card", |s, f| f
    .debug_struct("Card")
    .field("actions", &s.actions.len())
    .field("summary_bytes", &s.summary.len())
    .finish_non_exhaustive());
redacted!(Request, "Request", |s, f| f
    .debug_struct("Request")
    .field("request_id", &s.request_id)
    .field("session_id", &s.session_id)
    .field("card", &s.card)
    .finish_non_exhaustive());
redacted!(Pending, "Pending", |s, f| f.debug_struct("Pending").field("requests", &s.requests.len()).finish());
redacted!(CardAction, "CardAction", |s, f| f
    .debug_struct("CardAction")
    .field("id", &s.id)
    .field("outcome", &s.outcome)
    .finish_non_exhaustive());
redacted!(AnswerSpec, "AnswerSpec", |s, f| f
    .debug_struct("AnswerSpec")
    .field("command_id", &s.command_id)
    .field("request_id", &s.request_id)
    .field("outcome", &s.outcome)
    .finish_non_exhaustive());
redacted!(pb::PendingRequest, "PendingRequest", |s, f| f
    .debug_struct("PendingRequest")
    .field("request_id", &s.request_id)
    .field("session_id", &s.session_id)
    .finish_non_exhaustive());
redacted!(pb::ApprovalCard, "ApprovalCard", |s, f| f
    .debug_struct("ApprovalCard")
    .field("actions", &s.actions.len())
    .finish_non_exhaustive());
redacted!(pb::CardPreview, "CardPreview", |s, f| f
    .debug_struct("CardPreview")
    .field("text_bytes", &s.text.len())
    .field("full_input_bytes", &s.full_input.len())
    .finish_non_exhaustive());
redacted!(pb::ListPendingResponse, "ListPendingResponse", |s, f| f
    .debug_struct("ListPendingResponse")
    .field("requests", &s.requests.len())
    .finish_non_exhaustive());
// A question's answer may carry a secret: the request that holds it has no generated `Debug` either, though this client sends none.
redacted!(pb::QuestionAnswer, "QuestionAnswer", |s, f| f
    .debug_struct("QuestionAnswer")
    .field("question_id", &s.question_id)
    .finish_non_exhaustive());
redacted!(pb::AnswerRequest, "AnswerRequest", |s, f| f
    .debug_struct("AnswerRequest")
    .field("command_id", &s.command_id)
    .field("request_id", &s.request_id)
    .finish_non_exhaustive());

impl HostClient {
    /// Every pending request of the host's incarnation. The answer may be large (the host keeps it under ~29 MiB); the
    /// transport takes up to `MAX_MESSAGE_BYTES`.
    pub async fn list_pending(&self) -> Result<Pending, LinkError> {
        Ok(self.unary(&LIST_PENDING_RPC, &pb::ListPendingRequest {}).await?.into())
    }

    /// One click's answer: the outcome and option id are the action's, unchanged, and no text is sent.
    pub async fn answer(&self, spec: AnswerSpec) -> Result<(), LinkError> {
        let request = pb::AnswerRequest {
            command_id: spec.command_id,
            incarnation: spec.incarnation,
            request_id: spec.request_id,
            outcome: spec.outcome,
            option_id: spec.option_id,
            text: None,
            answers: Vec::new(),
        };
        self.unary(&ANSWER_RPC, &request).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests;
