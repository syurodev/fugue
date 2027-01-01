//! What a request may look like. Everything it holds is bounded here, once, before the owner
//! keeps it.

use std::collections::HashSet;

use fugue_platform::errcode::{Code, Error};
use unicode_general_category::{get_general_category, GeneralCategory};
use unicode_normalization::UnicodeNormalization;

use crate::policy::TagPolicy;
use crate::types::{Binding, Choice, Kind, Outcome, Spec};
use crate::{
    vendor_operation_key, MAX_GRANT_LABEL_BYTES, MAX_ID_BYTES, MAX_OPTIONS, MAX_PROMPT_BYTES, MAX_QUESTIONS, MAX_RELAYED_DETAIL_BYTES,
    MAX_REQUEST_BYTES, MAX_RISK_BYTES, MAX_SUMMARY_BYTES,
};

fn invalid(message: impl Into<String>) -> Error {
    Error::new(Code::InvalidArgument, message)
}

/// Fails typed when content is past its limit.
pub(crate) fn bounded(content: &str, limit: usize, what: &str) -> Result<(), Error> {
    if content.len() > limit {
        return Err(Error::new(Code::InteractionTextTooLarge, format!("interaction {what} exceeds its size limit")));
    }
    Ok(())
}

pub(crate) fn validate(spec: &Spec, tags: Option<&dyn TagPolicy>) -> Result<(), Error> {
    if spec.operation_id.is_empty() {
        return Err(invalid("interaction operation ID is required"));
    }
    bounded(&spec.summary, MAX_SUMMARY_BYTES, "summary")?;
    bounded(&spec.risk, MAX_RISK_BYTES, "risk")?;
    bounded(&spec.grant_scope_label, MAX_GRANT_LABEL_BYTES, "grant scope label")?;
    identifiers(spec)?;
    bounded_total(spec)?;
    // A native confirm shows in it what it is about to write; the Go host allows it to a relayed one only.
    if !spec.detail.is_empty() && spec.kind != Kind::Confirm {
        return Err(invalid("interaction detail is allowed only on confirm requests"));
    }
    if spec.relayed {
        return relayed(spec);
    }
    native_binding(&spec.binding)?;
    match spec.kind {
        Kind::Confirm => confirm(spec, tags),
        Kind::Select => {
            if !spec.offers.is_empty() {
                return Err(invalid("select interaction must not offer confirm outcomes"));
            }
            if !spec.questions.is_empty() {
                return Err(invalid("select interaction must not carry questions"));
            }
            bounded(&spec.body, MAX_PROMPT_BYTES, "selection body")?;
            options(&spec.options, 1, "selection")
        }
        Kind::Question => {
            if !spec.offers.is_empty() || !spec.options.is_empty() {
                return Err(invalid("question interaction must not carry confirm offers or top-level options"));
            }
            questions(spec)
        }
        Kind::Action => action(spec),
    }
}

/// Words for the user alone: an action has nothing to choose and nothing an answer could grant.
fn action(spec: &Spec) -> Result<(), Error> {
    if !spec.offers.is_empty() || !spec.options.is_empty() || !spec.questions.is_empty() {
        return Err(invalid("action interaction carries only a summary and a body"));
    }
    bounded(&spec.body, MAX_PROMPT_BYTES, "action body")
}

/// The parts have their own limits; together they have one too.
fn bounded_total(spec: &Spec) -> Result<(), Error> {
    if spec.bytes() > MAX_REQUEST_BYTES {
        return Err(Error::new(Code::InteractionTextTooLarge, "interaction request exceeds its size limit"));
    }
    Ok(())
}

/// A label as a reader would compare it: without what cannot be seen, then composed, blanks
/// collapsed. Case stays: `-v` and `-V` are two answers.
fn label_key(label: &str) -> String {
    let unseen = |c: char| {
        (c.is_control() && !c.is_whitespace())
            || get_general_category(c) == GeneralCategory::Format
            || matches!(c, '\u{34F}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{2800}' | '\u{3164}' | '\u{FFA0}')
            || matches!(c, '\u{180B}'..='\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0000}'..='\u{E0FFF}')
    };
    let seen: String = label.chars().filter(|c| !unseen(*c)).nfc().collect();
    seen.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn identifiers(spec: &Spec) -> Result<(), Error> {
    let b = &spec.binding;
    let ids = [
        &b.session_id,
        &b.workspace_id,
        &b.invocation_id,
        &b.attempt_id,
        &b.tool_name,
        &b.target_revision,
        &b.env_tag,
        &b.turn_id,
        &b.vendor_request_id,
        &b.worker_id,
        &b.worker_name,
        &b.args_digest,
    ];
    ids.into_iter().try_for_each(|id| bounded(id, MAX_ID_BYTES, "identifier"))?;
    // A key or an operation id holds its parts encoded, and so is longer than one of them.
    bounded(&b.grant_scope_key, MAX_PROMPT_BYTES, "grant scope key")?;
    bounded(&spec.operation_id, 8 * MAX_ID_BYTES, "operation ID")
}

fn options(options: &[Choice], least: usize, what: &str) -> Result<(), Error> {
    if options.len() < least {
        return Err(invalid(format!("{what} interaction requires at least one option")));
    }
    if options.len() > MAX_OPTIONS {
        return Err(invalid(format!("{what} interaction exceeds the option limit")));
    }
    let mut seen = HashSet::new();
    let mut labels = HashSet::new();
    for option in options {
        let label = label_key(&option.label);
        if option.id.is_empty() || label.is_empty() {
            return Err(invalid(format!("{what} option requires both ID and label")));
        }
        if !seen.insert(&option.id) {
            return Err(invalid(format!("{what} options must have distinct IDs")));
        }
        // Two buttons that read the same leave the user to guess what a click does.
        if !labels.insert(label) {
            return Err(invalid(format!("{what} options must have distinct labels")));
        }
        // An id of a question option is the vendor's label as it wrote it.
        bounded(&option.id, MAX_PROMPT_BYTES, "option ID")?;
        bounded(&option.label, MAX_PROMPT_BYTES, "option label")?;
        bounded(&option.description, MAX_PROMPT_BYTES, "option description")?;
    }
    Ok(())
}

fn native_binding(b: &Binding) -> Result<(), Error> {
    if !b.turn_id.is_empty() || !b.vendor_request_id.is_empty() {
        return Err(invalid("native binding must not carry vendor fields"));
    }
    let incomplete = b.session_id.is_empty()
        || b.invocation_id.is_empty()
        || b.attempt_id.is_empty()
        || b.tool_name.is_empty()
        || b.check_generation == 0;
    if incomplete {
        return Err(invalid("interaction binding is incomplete"));
    }
    Ok(())
}

fn confirm(spec: &Spec, tags: Option<&dyn TagPolicy>) -> Result<(), Error> {
    if !spec.questions.is_empty() || !spec.body.is_empty() {
        return Err(invalid("confirm interaction must not carry question content"));
    }
    if !spec.options.is_empty() {
        return Err(invalid("confirm interaction must not carry selection options"));
    }
    bounded(&spec.detail, MAX_RELAYED_DETAIL_BYTES, "detail")?;
    if spec.offers.is_empty() {
        return Err(invalid("confirm interaction requires at least one offered outcome"));
    }
    for (at, offer) in spec.offers.iter().enumerate() {
        if !matches!(offer, Outcome::AllowedOnce | Outcome::AllowedSession) {
            return Err(invalid("confirm offers only approval outcomes"));
        }
        if spec.offers[..at].contains(offer) {
            return Err(invalid("confirm offers must be distinct"));
        }
    }
    if spec.offers.contains(&Outcome::AllowedSession) {
        if spec.binding.grant_scope_key.is_empty() {
            return Err(invalid("allowed_session offer requires a non-empty grant scope key"));
        }
        // A target whose tag needs confirmation asks every time; without a policy every target does.
        if spec.binding.has_target && tags.is_none_or(|tags| tags.requires_confirmation(&spec.binding.env_tag)) {
            return Err(invalid("requests that always ask never offer a session grant"));
        }
    }
    Ok(())
}

/// A vendor's request: no rule of Fugue applies to it, so it offers no outcome of Fugue's.
fn relayed(spec: &Spec) -> Result<(), Error> {
    if !matches!(spec.kind, Kind::Confirm | Kind::Question) {
        return Err(invalid("relayed requests are confirm or question interactions"));
    }
    if !spec.offers.is_empty() {
        return Err(invalid("relayed requests never offer Fugue outcomes"));
    }
    let b = &spec.binding;
    if !b.invocation_id.is_empty() || !b.attempt_id.is_empty() || b.check_generation != 0 || !b.args_digest.is_empty() {
        return Err(invalid("relayed binding must not carry native fields"));
    }
    if spec.operation_id != vendor_operation_key(&b.session_id, &b.turn_id, &b.vendor_request_id)? {
        return Err(invalid("relayed operation ID must be built by VendorOperationKey from its binding"));
    }
    if spec.kind == Kind::Question {
        if !spec.options.is_empty() {
            return Err(invalid("relayed question carries questions, not top-level options"));
        }
        return questions(spec);
    }
    if !spec.questions.is_empty() || !spec.body.is_empty() {
        return Err(invalid("relayed confirm carries only the vendor summary, detail and options"));
    }
    bounded(&spec.detail, MAX_RELAYED_DETAIL_BYTES, "detail")?;
    options(&spec.options, 1, "relayed")
}

fn questions(spec: &Spec) -> Result<(), Error> {
    if spec.questions.is_empty() {
        return Err(invalid("question interaction requires at least one question"));
    }
    if spec.questions.len() > MAX_QUESTIONS {
        return Err(invalid("question interaction exceeds the question limit"));
    }
    bounded(&spec.body, MAX_PROMPT_BYTES, "question body")?;
    let mut seen = HashSet::new();
    for q in &spec.questions {
        if q.id.is_empty() || q.question.is_empty() {
            return Err(invalid("question requires both ID and text"));
        }
        if !seen.insert(&q.id) {
            return Err(invalid("question IDs must be distinct"));
        }
        bounded(&q.id, MAX_ID_BYTES, "question ID")?;
        bounded(&q.question, MAX_PROMPT_BYTES, "question text")?;
        bounded(&q.header, MAX_PROMPT_BYTES, "question header")?;
        options(&q.options, 0, "question")?;
    }
    Ok(())
}
