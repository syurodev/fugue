//! Requests the CLI makes of the host: can_use_tool and request_user_dialog, relayed to the user,
//! and the answer written back. AskUserQuestion is answered with its original questions and the
//! answers keyed by question text.

use std::collections::{BTreeMap, HashMap};

use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::{Decision, Observation, QuestionItem, QuestionOption, RequestOption, ServerRequest, ServerRequestKind};
use serde::Serialize;
use serde_json::value::RawValue;

use super::{Frame, Normalizer};
use crate::limits::{prefix, safe_id, MAX_ID_BYTES, MAX_INBOUND};
use crate::redact::mask;
use crate::tracked::Recent;
use crate::wire::{self, Obj, Read};

/// The most of a request subject that is relayed; a larger one is refused, never cut.
const MAX_DETAIL_BYTES: usize = 32 << 10;
const MAX_QUESTIONS: usize = 4;
const MAX_OPTIONS: usize = 20;
const SESSION_HINT: &str = "Allow for this session, per the vendor's own suggestion";

/// What the answer of one AskUserQuestion needs.
struct Ask {
    /// The untouched questions array.
    questions: String,
    texts: Vec<String>,
    /// Per question: an option key that was masked, to the model's own label.
    masked: Vec<HashMap<String, String>>,
}

pub(super) struct Inbound {
    suggestions: Recent<String>,
    asks: Recent<Ask>,
}

impl Default for Inbound {
    fn default() -> Self {
        Self { suggestions: Recent::new(MAX_INBOUND), asks: Recent::new(MAX_INBOUND) }
    }
}

impl Inbound {
    pub(super) fn forget(&mut self, id: &str) {
        self.suggestions.take(id);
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
    dialog: Option<&'a RawValue>,
}

fn read<'a>(body: &Obj<'a>) -> Read<Request<'a>> {
    let request = body.obj("request")?;
    Ok(Request {
        id: body.str("request_id")?,
        subtype: request.str("subtype")?,
        tool_name: prefix(&request.str("tool_name")?, MAX_ID_BYTES).to_owned(),
        input: request.get("input"),
        tool_use_id: request.str("tool_use_id")?,
        suggestions: request.get("permission_suggestions"),
        interactive: request.bool("requires_user_interaction")?,
        dialog: request.get("dialog"),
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
                    let key = format!("redacted-{}", options.len() + 1);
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
        let request = match read(&frame.body) {
            Ok(r) if !r.id.is_empty() && safe_id(&r.id) && safe_id(&r.tool_use_id) => r,
            _ => return self.unsupported(&frame.env, "control_request"),
        };
        match request.subtype.as_str() {
            "can_use_tool" => self.permission_request(frame, request),
            "request_user_dialog" => {
                let Some(mut subject) = detail(request.dialog) else {
                    return self.unsupported(&frame.env, "control_request/request_user_dialog");
                };
                mask(self.redactor.as_ref(), &mut subject);
                let card = self.card(request, "request_user_dialog", ServerRequestKind::Question, "Claude asks for input", subject);
                Observation { server_request: Some(card), ..Observation::default() }
            }
            other => {
                let label = format!("control_request/{other}");
                self.unsupported(&frame.env, &label)
            }
        }
    }

    fn card(&self, request: Request<'_>, method: &str, kind: ServerRequestKind, summary: &str, detail: String) -> ServerRequest {
        ServerRequest {
            request_id: request.id,
            turn_id: self.current_turn(),
            item_id: request.tool_use_id,
            worker_id: String::new(),
            method: method.to_owned(),
            kind,
            summary: summary.to_owned(),
            detail,
            options: Vec::new(),
            option_details: Vec::new(),
            questions: Vec::new(),
            question_options: Vec::new(),
            allow_free_text: false,
        }
    }

    fn permission_request(&mut self, frame: &Frame<'_>, request: Request<'_>) -> Observation {
        let Some(mut subject) = detail(request.input) else {
            return self.unsupported(&frame.env, "control_request/can_use_tool");
        };
        mask(self.redactor.as_ref(), &mut subject);
        let mut summary = request.tool_name.clone();
        if summary.is_empty() {
            "Claude requests permission".clone_into(&mut summary);
        }
        let mut kind = ServerRequestKind::Confirm;
        let mut card_questions = Vec::new();
        // A tool whose card is the person's answer is a question, never auto-answered.
        if request.interactive {
            kind = ServerRequestKind::Question;
            let ask = (request.tool_name == "AskUserQuestion").then(|| request.input.and_then(|raw| self.ask_card(raw))).flatten();
            if let Some((items, ask)) = ask {
                let texts: Vec<&str> = items.iter().map(|q| q.question.as_str()).collect();
                summary = bound(&texts.join("; "), 2 << 10);
                card_questions = items;
                self.inbound.asks.insert(&request.id, ask);
            }
        }
        // Without readable suggestions there is no session grant to offer.
        let suggestions = detail(request.suggestions).filter(|s| s != "{}");
        let option = |id: &str, name: &str, kind: &str| RequestOption { id: id.to_owned(), name: name.to_owned(), kind: kind.to_owned() };
        let mut options = vec![option("allow", "Allow", ""), option("deny", "Deny", "")];
        if let Some(suggestions) = suggestions {
            options.insert(1, option("allow_session", "Allow for session", SESSION_HINT));
            self.inbound.suggestions.insert(&request.id, suggestions);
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
    /// consumed, so the caller must refuse a second answer itself.
    pub fn control_answer(&mut self, request_id: &str, decision: &Decision) -> Result<Vec<u8>, Error> {
        let suggestions = self.inbound.suggestions.take(request_id);
        let ask = self.inbound.asks.take(request_id);
        answer(request_id, decision, suggestions.as_deref(), ask.as_ref())
    }

    /// Releases the unanswered requests and the nested ownership links when the session closes.
    pub fn close(&mut self) {
        self.inbound.suggestions.clear();
        self.inbound.asks.clear();
        self.subagents.forget_links();
    }

    /// The unanswered permission requests remembered, and questions.
    pub fn pending_requests(&self) -> (usize, usize) {
        (self.inbound.suggestions.len(), self.inbound.asks.len())
    }
}

#[derive(Serialize)]
struct Frame2<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    response: Body<'a>,
}

#[derive(Serialize)]
struct Body<'a> {
    subtype: &'static str,
    request_id: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    error: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    response: Option<Box<RawValue>>,
}

#[derive(Serialize)]
struct Behavior<'a> {
    behavior: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    answers: Option<&'a BTreeMap<String, Vec<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'a str>,
}

#[derive(Serialize)]
struct Deny<'a> {
    behavior: &'static str,
    message: &'a str,
}

#[derive(Serialize)]
struct AskAllow<'a> {
    behavior: &'static str,
    #[serde(rename = "updatedInput")]
    updated_input: AskInput<'a>,
}

#[derive(Serialize)]
struct AskInput<'a> {
    questions: &'a RawValue,
    answers: BTreeMap<&'a str, String>,
}

#[derive(Serialize)]
struct Scoped {
    behavior: &'static str,
    #[serde(rename = "updatedPermissions")]
    updated_permissions: Vec<BTreeMap<String, Box<RawValue>>>,
}

fn internal() -> Error {
    Error::new(Code::Internal, "encode claude control answer")
}

fn raw(value: &impl Serialize) -> Result<Box<RawValue>, Error> {
    let bytes = crate::outbound::encode(value)?;
    String::from_utf8(bytes).ok().and_then(|text| RawValue::from_string(text).ok()).ok_or_else(internal)
}

/// The vendor's suggestions with every update scoped to this session, so nothing lands in a
/// settings file; `None` without readable ones.
fn scoped(suggestions: &str) -> Result<Option<Box<RawValue>>, Error> {
    let Ok(updates) = serde_json::from_str::<Vec<Option<BTreeMap<String, Box<RawValue>>>>>(suggestions) else { return Ok(None) };
    if updates.is_empty() {
        return Ok(None);
    }
    let destination = raw(&"session")?;
    let updated_permissions = updates
        .into_iter()
        .flatten()
        .map(|mut update| {
            update.insert("destination".to_owned(), destination.clone());
            update
        })
        .collect();
    raw(&Scoped { behavior: "allow", updated_permissions }).map(Some)
}

fn ask_payload(ask: &Ask, answers: &BTreeMap<String, Vec<String>>) -> Result<Box<RawValue>, Error> {
    let mut by_text = BTreeMap::new();
    for (at, (text, masked)) in ask.texts.iter().zip(&ask.masked).enumerate() {
        let Some(values) = answers.get(&format!("q{}", at + 1)).filter(|v| !v.is_empty()) else { continue };
        let values: Vec<&str> = values.iter().map(|v| masked.get(v).unwrap_or(v).as_str()).collect();
        by_text.insert(text.as_str(), values.join(", "));
    }
    let questions: &RawValue = serde_json::from_str(&ask.questions).map_err(|_| internal())?;
    raw(&AskAllow { behavior: "allow", updated_input: AskInput { questions, answers: by_text } })
}

fn answer(id: &str, decision: &Decision, suggestions: Option<&str>, ask: Option<&Ask>) -> Result<Vec<u8>, Error> {
    let failed = |error| Ok::<_, Error>(("error", error, None));
    let success = |payload| Ok::<_, Error>(("success", "", Some(payload)));
    let allow = || raw(&Behavior { behavior: "allow", answers: None, message: None });
    // A decision the host never obtained is an error, never a choice the user did not make.
    let (subtype, error, response) = if decision.failed {
        failed("claude control request failed")?
    } else if decision.cancelled {
        failed("the request was cancelled")?
    } else if !decision.allow {
        success(raw(&Deny { behavior: "deny", message: &decision.message })?)?
    } else if let Some(ask) = ask {
        success(ask_payload(ask, &decision.answers)?)?
    } else if !decision.answers.is_empty() {
        success(raw(&Behavior { behavior: "allow", answers: Some(&decision.answers), message: None })?)?
    } else if decision.allow_session {
        success(match suggestions.map(scoped).transpose()?.flatten() {
            Some(payload) => payload,
            None => allow()?,
        })?
    } else {
        success(allow()?)?
    };
    crate::outbound::encode(&Frame2 { kind: "control_response", response: Body { subtype, request_id: id, error, response } })
}
