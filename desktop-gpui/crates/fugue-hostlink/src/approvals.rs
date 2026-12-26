//! Approvals over the Host API (FUG-416): the plain values the UI receives from `InteractionService.ListPending`, the two
//! typed calls (`ListPending`, `Answer`) and the redacted `Debug` of the messages that carry a command, a summary or a
//! full input.
//!
//! The host decides how a request is shown and answered (FUG-415): the card's wording, risk, actions and preview arrive
//! ready. Nothing here classifies a risk or words an answer. Two things are kept out of the plain values on purpose: the raw
//! `summary` and `detail` fields (a card never draws them; `detail` is read once, when the card says it is the full input,
//! and is not kept otherwise) and the question lists (answering a question is the Inbox's job).

use std::sync::Arc;

use super::approvals_form::{CardKind, QuestionForm};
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
    pub label: Arc<str>,
    pub tone: RiskTone,
    pub careful: bool,
}

/// One answer button. `outcome` and `option_id` are sent to `Answer` exactly as they are here.
#[derive(Clone, PartialEq, Eq)]
pub struct CardAction {
    pub id: String,
    pub label: Arc<str>,
    pub outcome: String,
    pub option_id: Option<String>,
    pub emphasis: Emphasis,
    /// The tooltip: the scope a session grant covers, or the vendor's own wording.
    pub explanation: Arc<str>,
}

/// What the card shows of the input: the host's escaped text, and the whole input behind "Show full" when there is one.
#[derive(Clone, PartialEq, Eq)]
pub struct Preview {
    /// The host's escaped text, forced left to right (`ltr`), with a trailing ellipsis when the host cut it.
    pub text: Arc<str>,
    pub language: String,
    /// The text behind "Show full", already chosen by `full_input_of` and forced left to right; `None` means no button.
    pub full: Option<Arc<str>>,
    pub hidden_field_count: u32,
    pub text_truncated: bool,
    /// The host cut the full input: a muted line under the full box says so.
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
    pub title: Arc<str>,
    pub worker_label: Arc<str>,
    /// Escaped, left to right, with an ellipsis when the host cut it.
    pub summary: Arc<str>,
    /// The wording of a question or select request; empty for a confirm request. Same treatment as `summary`.
    pub prompt: Arc<str>,
    pub risk: Risk,
    pub actions: Vec<CardAction>,
    pub preview: Preview,
    /// The host escaped hidden characters, or strong right-to-left letters, anywhere on the card (preview, full input, title,
    /// summary, vendor labels and explanations): the card shows a warning line for each.
    pub has_hidden_characters: bool,
    pub has_rtl_characters: bool,
    /// The host detected mixed-script homoglyphs, combining overlay marks, or strong right-to-left letters.
    pub mixed_script: bool,
    /// What the host says the request is, and the card's kind line (FUG-418).
    pub kind: CardKind,
    pub heading: Arc<str>,
    /// The text shown with the questions (a team proposal's plan), with an ellipsis when the host cut it.
    pub body: Arc<str>,
    /// The answer form of a question request, one entry per question; empty otherwise.
    pub questions: Vec<QuestionForm>,
    /// How a question is dismissed ("Deny" or "Cancel"); `None` for a request that is not a question.
    pub cancel_action: Option<CardAction>,
    pub submit_label: Arc<str>,
    /// The in-flight label shown while an answer is being sent.
    pub answering_label: Arc<str>,
    /// The read-only note shown on a team proposal card.
    pub team_proposal_note: Arc<str>,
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
    /// A question or team proposal request has no actions: the transcript draws it as a read-only row. The Inbox answers a
    /// question.
    pub fn is_read_only(&self) -> bool {
        self.card.actions.is_empty()
    }
}

/// The host's snapshot of every pending request.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Pending {
    pub requests: Vec<Request>,
}

/// A host string forced to read left to right in logical order, so a command never displays in another order than it runs.
/// The host escapes controls and bidi marks, but Hebrew and Arabic letters pass, and the text shaper reorders them. Each line is
/// wrapped as LRM (the paragraph is left to right), LRO ... PDF (an override: strong right-to-left letters keep their place).
/// Any embedding, override or isolate control already in the text is written as a visible `\u{HEX}` (escape, never strip), so
/// none can end the override early. An empty line stays empty.
pub fn ltr(text: &str) -> Arc<str> {
    const LRM: char = '\u{200E}';
    const LRO: char = '\u{202D}';
    const PDF: char = '\u{202C}';
    let mut out = String::with_capacity(text.len() + 8);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if line.is_empty() {
            continue;
        }
        out.push(LRM);
        out.push(LRO);
        for c in line.chars() {
            if matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') {
                out.push_str(&format!("\\u{{{:X}}}", c as u32));
            } else {
                out.push(c);
            }
        }
        out.push(PDF);
    }
    out.into()
}

/// `ltr` of a string with an ellipsis when the host cut it.
pub(crate) fn ltr_cut(text: &str, cut: bool) -> Arc<str> {
    if cut {
        ltr(&format!("{text}\u{2026}"))
    } else {
        ltr(text)
    }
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

fn card_action(a: pb::CardAction) -> CardAction {
    CardAction {
        id: a.id,
        label: ltr(&a.label),
        emphasis: emphasis(&a.emphasis),
        outcome: a.outcome,
        option_id: a.option_id,
        explanation: ltr(&a.explanation),
    }
}

impl From<pb::PendingRequest> for Request {
    fn from(r: pb::PendingRequest) -> Self {
        let card = r.card.unwrap_or_default();
        let preview = card.preview.unwrap_or_default();
        let risk = card.risk.unwrap_or_default();
        // A kind this client does not know offers no action and no form.
        let unknown = CardKind::of(&card.kind) == CardKind::Unknown;
        let full = full_input_of(&preview, &r.detail).map(|f| ltr_cut(&f, preview.full_input_truncated));
        Self {
            request_id: r.request_id,
            incarnation: r.incarnation,
            session_id: r.session_id,
            card: Card {
                title: ltr(&card.title),
                worker_label: ltr(&card.worker_label),
                summary: ltr_cut(&card.summary, card.summary_truncated),
                prompt: ltr_cut(&card.prompt, card.prompt_truncated),
                risk: Risk { label: ltr(&risk.label), tone: tone(&risk.tone), careful: risk.careful },
                actions: if unknown { Vec::new() } else { card.actions.into_iter().map(card_action).collect() },
                preview: Preview {
                    text: ltr_cut(&preview.text, preview.text_truncated),
                    language: preview.language,
                    full,
                    hidden_field_count: preview.hidden_field_count,
                    text_truncated: preview.text_truncated,
                    full_truncated: preview.full_input_truncated,
                },
                has_hidden_characters: card.has_hidden_characters,
                has_rtl_characters: card.has_rtl_characters,
                mixed_script: card.mixed_script,
                kind: CardKind::of(&card.kind),
                heading: ltr(&card.heading),
                body: ltr_cut(&card.body, card.body_truncated),
                questions: if unknown { Vec::new() } else { card.questions.into_iter().map(Into::into).collect() },
                cancel_action: card.cancel_action.filter(|_| !unknown).map(card_action),
                submit_label: ltr(&card.submit_label),
                answering_label: ltr(&card.answering_label),
                team_proposal_note: ltr(&card.team_proposal_note),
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

/// The option by which Claude is refused, and what it is told then. Claude Code makes an error result of the text, and an
/// empty one is refused by its API for the rest of the conversation. No other vendor names an option so.
const CLAUDE_DENY: &str = "deny";
const DENIED: &str = "The user declined this request.";

impl AnswerSpec {
    /// The wire request: the action's outcome and option id unchanged, and no text but the one Claude needs.
    fn into_request(self) -> pb::AnswerRequest {
        let text = (self.option_id.as_deref() == Some(CLAUDE_DENY)).then(|| DENIED.to_owned());
        pb::AnswerRequest {
            command_id: self.command_id,
            incarnation: self.incarnation,
            request_id: self.request_id,
            outcome: self.outcome,
            option_id: self.option_id,
            text,
            answers: Vec::new(),
        }
    }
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
    .field("full_truncated", &s.full_truncated)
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

    /// One click's answer.
    pub async fn answer(&self, spec: AnswerSpec) -> Result<(), LinkError> {
        self.unary(&ANSWER_RPC, &spec.into_request()).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests;
