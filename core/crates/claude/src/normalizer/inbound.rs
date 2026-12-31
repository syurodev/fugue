//! Requests the CLI makes of the host. can_use_tool is relayed to the user and the answer written
//! back; AskUserQuestion is answered with its original questions and the answers keyed by question
//! text. Every other request that has a usable id is refused, so that the CLI never waits.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use fugue_platform::errcode::Error;
use fugue_transcript::Redactor;
use fugue_vendor_contract::{
    Decision, Observation, QuestionItem, QuestionOption, RequestDetail, RequestOption, ServerRequest, ServerRequestKind,
};
use serde_json::value::RawValue;

use super::answer::answer;
use super::grant::{Grant, Places};
use super::seen::Seen;
use super::{Frame, Normalizer};
use crate::limits::{prefix, safe_id, MAX_ID_BYTES, MAX_INBOUND};
use crate::redact::{cut, mask};
use crate::tracked::Recent;
use crate::wire::{self, Obj, Read};

/// The most of a tool input that is relayed, what the host's interaction owner takes; a larger
/// one is refused, never cut.
const MAX_DETAIL_BYTES: usize = 256 << 10;
const MAX_QUESTIONS: usize = 4;
const MAX_OPTIONS: usize = 20;

/// What the answer of one AskUserQuestion needs.
pub(super) struct Ask {
    /// The untouched questions array.
    pub(super) questions: String,
    pub(super) texts: Vec<String>,
    /// Per question: an option key that was masked, to the model's own label.
    pub(super) masked: Vec<HashMap<String, String>>,
}

pub(super) struct Inbound {
    grants: Recent<Grant>,
    asks: Recent<Ask>,
    seen: Seen,
    places: Places,
    /// The id of the request the last line asked and nobody will be asked about.
    refused: Option<String>,
}

impl Default for Inbound {
    fn default() -> Self {
        Self {
            grants: Recent::new(MAX_INBOUND),
            asks: Recent::new(MAX_INBOUND),
            seen: Seen::default(),
            places: Places::default(),
            refused: None,
        }
    }
}

impl Inbound {
    pub(super) fn forget(&mut self, id: &str) {
        self.grants.take(id);
        self.asks.take(id);
    }
}

struct Request<'a> {
    id: String,
    subtype: String,
    tool_name: String,
    input: Option<&'a RawValue>,
    tool_use_id: String,
    suggestions: Option<&'a RawValue>,
    interactive: bool,
    /// The subagent run that asks; empty for the lead.
    agent_id: String,
}

fn read<'a>(redactor: &dyn Redactor, body: &Obj<'a>) -> Read<Request<'a>> {
    let request = body.obj("request")?;
    Ok(Request {
        id: body.str("request_id")?,
        subtype: request.str("subtype")?,
        tool_name: cut(redactor, &request.str("tool_name")?, MAX_ID_BYTES),
        input: request.raw("input"),
        tool_use_id: request.str("tool_use_id")?,
        suggestions: request.get("permission_suggestions"),
        interactive: request.bool("requires_user_interaction")?,
        agent_id: request.str("agent_id")?,
    })
}

/// The compacted payload, `{}` when absent; `None` when too large to relay whole.
fn detail(raw: Option<&RawValue>) -> Option<String> {
    let text = raw.map_or_else(|| "{}".to_owned(), |raw| wire::compact(raw.get()));
    (text.len() <= MAX_DETAIL_BYTES).then_some(text)
}

/// Untrusted text cut to `limit` bytes with an ellipsis.
fn bound(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    format!("{}\u{2026}", prefix(text, limit.saturating_sub('\u{2026}'.len_utf8())))
}

struct Question {
    text: String,
    header: String,
    multi: bool,
    /// `(label, description)`.
    options: Vec<(String, String)>,
}

/// A well-formed list of one to four questions with distinct, non-empty texts.
fn questions(input: &RawValue) -> Read<(String, Vec<Question>)> {
    let body = Obj::parse(input.get())?;
    let raw = body.get("questions").ok_or(wire::Bad)?;
    let list = wire::objects(raw)?;
    if list.is_empty() || list.len() > MAX_QUESTIONS {
        return Err(wire::Bad);
    }
    let mut questions: Vec<Question> = Vec::with_capacity(list.len());
    for q in list {
        let text = q.str("question")?;
        if text.is_empty() || questions.iter().any(|seen| seen.text == text) {
            return Err(wire::Bad);
        }
        let options = q.objects("options")?.iter().map(|o| Ok((o.str("label")?, o.str("description")?))).collect::<Read<_>>()?;
        questions.push(Question { text, header: q.str("header")?, multi: q.bool("multiSelect")?, options });
    }
    Ok((wire::compact(raw.get()), questions))
}

impl Normalizer {
    /// The relayed card and the answer key. The label is the option key; a label the redactor
    /// changes gets a stand-in key that the answer translates back.
    fn ask_card(&self, input: &RawValue) -> Option<(Vec<QuestionItem>, Ask)> {
        let (raw, questions) = questions(input).ok()?;
        let mut items = Vec::new();
        let mut ask = Ask { questions: raw, texts: Vec::new(), masked: Vec::new() };
        for (at, question) in questions.into_iter().enumerate() {
            let mut masked = HashMap::new();
            let mut seen: Vec<String> = Vec::new();
            let mut options = Vec::new();
            let labels: HashSet<String> = question.options.iter().map(|(label, _)| label.clone()).collect();
            for (label, description) in question.options {
                if label.is_empty() || seen.contains(&label) || options.len() >= MAX_OPTIONS {
                    continue;
                }
                seen.push(label.clone());
                // Mask before cutting, so that no cut leaves half a secret unrecognised.
                let mut shown = label.clone();
                mask(self.redactor.as_ref(), &mut shown);
                let key = if shown == label {
                    label
                } else {
                    // A stand-in must name neither a label of the model nor an earlier stand-in.
                    let key = (options.len() + 1..)
                        .map(|n| format!("redacted-{n}"))
                        .find(|key| !labels.contains(key) && !masked.contains_key(key))
                        .unwrap_or_default();
                    masked.insert(key.clone(), label);
                    key
                };
                let mut description = description;
                mask(self.redactor.as_ref(), &mut description);
                options.push(QuestionOption { key, label: bound(&shown, 1 << 10), description: bound(&description, 2 << 10) });
            }
            let mut header = question.header;
            let mut text = question.text.clone();
            mask(self.redactor.as_ref(), &mut header);
            mask(self.redactor.as_ref(), &mut text);
            items.push(QuestionItem {
                id: format!("q{}", at + 1),
                header: bound(&header, 256),
                question: bound(&text, 8 << 10),
                options,
                multi_select: question.multi,
                secret: false,
            });
            ask.texts.push(question.text);
            ask.masked.push(masked);
        }
        Some((items, ask))
    }

    pub(super) fn inbound_control(&mut self, frame: &Frame<'_>) -> Observation {
        let request = match read(self.redactor.as_ref(), &frame.body) {
            Ok(r) if !r.id.is_empty() && safe_id(&r.id) && safe_id(&r.tool_use_id) => r,
            _ => {
                if let Ok(id) = frame.body.str("request_id") {
                    if safe_id(&id) {
                        // Refused below, whether or not it was free.
                        let _ = self.inbound.seen.take(&id);
                    }
                    self.refuse(&id);
                }
                return self.unsupported(&frame.env, "control_request");
            }
        };
        // Decided before anything of the request is remembered: a second one under an id is
        // refused, and so is the answer of the first that was not written yet.
        if let Err(taken) = self.inbound.seen.take(&request.id) {
            self.refuse(&request.id);
            return self.unsupported(&frame.env, taken.label());
        }
        if request.subtype == "can_use_tool" {
            // The person is asked for the lead: nothing is waited for from the model. A background subagent asks
            // while the lead's own request is out.
            if request.agent_id.is_empty() {
                self.end_activity("requesting");
            }
            return self.permission_request(frame, request);
        }
        // No other request has a form the person could answer: dialogs among them.
        self.refuse(&request.id);
        let label = format!("control_request/{}", request.subtype);
        self.unsupported(&frame.env, &label)
    }

    /// Marks the request to be refused. Without an id nothing can be answered.
    fn refuse(&mut self, id: &str) {
        if !id.is_empty() && safe_id(id) {
            self.inbound.forget(id);
            self.inbound.refused = Some(id.to_owned());
        }
    }

    /// The id of a request the last line made that nobody will be asked about, and the line that
    /// tells the CLI so.
    pub(crate) fn take_refusal(&mut self) -> Option<(String, Vec<u8>)> {
        let id = self.inbound.refused.take()?;
        let line = self.control_answer(&id, &Decision { failed: true, ..Decision::default() }).ok()?;
        Some((id, line))
    }

    fn card(&self, request: Request<'_>, method: &str, kind: ServerRequestKind, summary: &str, detail: String) -> ServerRequest {
        ServerRequest {
            request_id: request.id,
            turn_id: self.current_turn(),
            item_id: request.tool_use_id,
            worker_id: String::new(),
            asker: self.asker(&request.agent_id),
            method: method.to_owned(),
            kind,
            summary: summary.to_owned(),
            detail: RequestDetail::new(detail),
            options: Vec::new(),
            option_details: Vec::new(),
            questions: Vec::new(),
            question_options: Vec::new(),
            allow_free_text: false,
        }
    }

    fn permission_request(&mut self, frame: &Frame<'_>, request: Request<'_>) -> Observation {
        let Some(subject) = detail(request.input) else {
            self.refuse(&request.id);
            return self.unsupported(&frame.env, "control_request/can_use_tool");
        };
        let mut summary = request.tool_name.clone();
        if summary.is_empty() {
            "Claude requests permission".clone_into(&mut summary);
        }
        let mut kind = ServerRequestKind::Confirm;
        let mut card_questions = Vec::new();
        // A tool that needs the person is a question only when its questions can be shown. Without
        // them its card is allowed or denied like any other: no typed text allows it.
        if request.interactive && request.tool_name == "AskUserQuestion" {
            if let Some((items, ask)) = request.input.and_then(|raw| self.ask_card(raw)) {
                let texts: Vec<&str> = items.iter().map(|q| q.question.as_str()).collect();
                summary = bound(&texts.join("; "), 2 << 10);
                kind = ServerRequestKind::Question;
                card_questions = items;
                self.inbound.asks.insert(&request.id, ask);
            }
        }
        // A grant is offered only when all of it can be read and named on the card.
        let grant = (!request.interactive)
            .then(|| detail(request.suggestions))
            .flatten()
            .and_then(|suggested| Grant::read(&suggested, &self.inbound.places, self.redactor.as_ref()));
        let option = |id: &str, name: &str, kind: &str| RequestOption { id: id.to_owned(), name: name.to_owned(), kind: kind.to_owned() };
        let mut options = vec![option("allow", "Allow", ""), option("deny", "Deny", "")];
        if let Some(grant) = grant {
            options.insert(1, option("allow_session", "Allow for session", &grant.words));
            self.inbound.grants.insert(&request.id, grant);
        }
        let allow_free_text = !card_questions.is_empty();
        let mut card = self.card(request, "can_use_tool", kind, &summary, subject);
        card.options = options.iter().map(|o| o.id.clone()).collect();
        card.option_details = options;
        card.questions = card_questions;
        card.allow_free_text = allow_free_text;
        Observation { server_request: Some(card), ..Observation::default() }
    }

    /// The `control_response` line of the user's decision. What was remembered of the request is
    /// consumed, so the caller must refuse a second answer itself. Under an id that was asked
    /// again the line is a failure, whatever the decision.
    pub fn control_answer(&mut self, request_id: &str, decision: &Decision) -> Result<Vec<u8>, Error> {
        let grant = self.inbound.grants.take(request_id);
        let ask = self.inbound.asks.take(request_id);
        if self.came_again(request_id) {
            return answer(request_id, &Decision { failed: true, ..Decision::default() }, None, None);
        }
        answer(request_id, decision, grant.as_ref(), ask.as_ref())
    }

    /// Whether a second request came under `request_id`.
    pub(crate) fn came_again(&self, request_id: &str) -> bool {
        self.inbound.seen.again(request_id)
    }

    /// Where the session works: what a grant may not reach past.
    pub(crate) fn set_places(&mut self, workspace: &Path, home: Option<&Path>) {
        self.inbound.places = Places::new(workspace, home);
    }

    /// Whether allowing this request for the session changes the permission mode to
    /// `acceptEdits`. Asked before [`Normalizer::control_answer`].
    pub(crate) fn grants_edits(&mut self, request_id: &str) -> bool {
        self.inbound.grants.get_mut(request_id).is_some_and(|grant| grant.accepts_edits)
    }

    /// Releases the unanswered requests and the nested ownership links when the session closes.
    pub fn close(&mut self) {
        self.inbound.grants.clear();
        self.inbound.asks.clear();
        self.subagents.forget_links();
    }

    /// The unanswered permission requests remembered, and questions.
    pub fn pending_requests(&self) -> (usize, usize) {
        (self.inbound.grants.len(), self.inbound.asks.len())
    }
}
