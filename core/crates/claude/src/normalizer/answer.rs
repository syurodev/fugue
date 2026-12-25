//! The `control_response` line of the user's decision.

use std::collections::BTreeMap;

use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::Decision;
use serde::Serialize;
use serde_json::value::RawValue;

use super::inbound::Ask;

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

pub(super) fn answer(id: &str, decision: &Decision, suggestions: Option<&str>, ask: Option<&Ask>) -> Result<Vec<u8>, Error> {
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
