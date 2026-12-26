//! The answer buttons: which there are, their order, their labels and how loud each one is. The
//! port of `approval_card_actions.go`.

use std::collections::HashMap;

use crate::escape::escape_marked;
use crate::model::{ApprovalCard, CardAction};
use crate::view::{View, ViewOption};
use crate::{EXPLAIN_MAX_BYTES, SHORT_MAX_BYTES};

/// The kinds of the Agent Client Protocol, carried in an option's description.
const PROTOCOL_KINDS: [(&str, &str); 4] =
    [("allow_once", "allow_once"), ("allow_always", "allow_always"), ("reject_once", "deny"), ("reject_always", "deny_always")];

fn protocol_kind(description: &str) -> Option<&'static str> {
    PROTOCOL_KINDS.iter().find(|(kind, _)| *kind == description).map(|(_, action)| *action)
}

/// What a vendor's option does, by its protocol kind or else by the ids the adapters use. A grant
/// wider than once is never labelled as once.
fn option_action(option: &ViewOption) -> &'static str {
    if let Some(action) = protocol_kind(&option.description) {
        return action;
    }
    match option.id.as_str() {
        "allow" | "accept" => "allow_once",
        "turn" => "allow_turn",
        "allow_session" | "acceptForSession" | "session" | "accept_session" => "allow_session",
        "accept_always" | "acceptWithExecpolicyAmendment" => "allow_always",
        "deny" | "decline" => "deny",
        "cancel" => "cancel",
        _ => "other",
    }
}

fn action(id: &str, outcome: &'static str) -> CardAction {
    CardAction { id: id.to_string(), outcome, ..CardAction::default() }
}

/// The buttons of a confirm card. A vendor's request is answered with the vendor's own options,
/// a check of Fugue's tools with outcomes.
pub(crate) fn confirm_actions(view: &View, careful: bool, unknown_risk: bool, card: &mut ApprovalCard) -> Vec<CardAction> {
    let offered = |outcome: &str| view.offered_outcomes.contains(&outcome);
    let relayed = !view.options.is_empty() && offered("answered");
    // A vendor's request carries no risk of its own, and an unknown one is no calm one: a grant
    // wider than once is then never the loud default.
    let wide_careful = careful || relayed || unknown_risk;
    let mut actions = Vec::new();
    if relayed {
        for option in &view.options {
            actions.push(relayed_action(option, card));
        }
        // Options that carry protocol kinds come from a vendor that takes no bare denial.
        let denies = actions.iter().any(|a| matches!(a.id.as_str(), "deny" | "deny_always"));
        let protocol = view.options.iter().any(|option| protocol_kind(&option.description).is_some());
        if !denies && !protocol && offered("denied") {
            actions.push(action("deny", "denied"));
        }
    } else {
        if offered("allowed_once") {
            actions.push(action("allow_once", "allowed_once"));
        }
        if offered("allowed_session") {
            let mut granted = action("allow_session", "allowed_session");
            granted.explanation = card.show(escape_marked(&view.grant_scope_label, EXPLAIN_MAX_BYTES, false));
            actions.push(granted);
        }
        if offered("denied") {
            actions.push(action("deny", "denied"));
        }
    }
    finish(actions, careful, wide_careful)
}

fn relayed_action(option: &ViewOption, card: &mut ApprovalCard) -> CardAction {
    let kind = option_action(option);
    let mut shown = action(kind, "answered");
    shown.option_id = option.id.clone();
    // The vendor's words on a grant wider than once or on an unknown option. A bare protocol
    // kind is not prose.
    if matches!(kind, "allow_turn" | "allow_session" | "allow_always" | "other") && protocol_kind(&option.description).is_none() {
        shown.explanation = card.show(escape_marked(&option.description, EXPLAIN_MAX_BYTES, true));
    }
    if kind == "other" {
        let mut label = escape_marked(&option.label, SHORT_MAX_BYTES, true);
        if label.text.is_empty() {
            label = escape_marked(&option.id, SHORT_MAX_BYTES, true);
        }
        shown.label = card.show(label);
    }
    shown
}

fn rank(id: &str) -> u8 {
    match id {
        "allow_once" => 0,
        "allow_turn" => 1,
        "allow_session" => 2,
        "allow_always" => 3,
        "other" => 4,
        "deny" => 5,
        "deny_always" => 6,
        _ => 7,
    }
}

fn label(id: &str) -> &'static str {
    match id {
        "allow_once" => "Allow once",
        "allow_turn" => "Allow for this turn",
        "allow_session" => "Allow for session",
        "allow_always" => "Always allow",
        "deny" => "Deny",
        "deny_always" => "Always deny",
        _ => "Cancel",
    }
}

fn emphasis(id: &str, dim_once: bool, wide_careful: bool) -> &'static str {
    match id {
        "allow_once" if dim_once => "secondary",
        "allow_once" => "primary",
        "allow_turn" | "allow_session" if !wide_careful => "primary",
        "deny" | "deny_always" => "danger",
        // Always allow, cancel and unknown options are never primary.
        _ => "bordered",
    }
}

/// Orders the actions, gives each its label and emphasis and makes the ids unique.
fn finish(mut actions: Vec<CardAction>, careful: bool, wide_careful: bool) -> Vec<CardAction> {
    actions.sort_by_key(|a| rank(&a.id));
    let loud_wider = !wide_careful && actions.iter().any(|a| a.id == "allow_session");
    let mut seen: HashMap<String, usize> = HashMap::new();
    for a in &mut actions {
        if a.label.is_empty() {
            a.label = label(&a.id).to_string();
        }
        a.emphasis = emphasis(&a.id, careful || loud_wider, wide_careful);
        let count = seen.entry(a.id.clone()).or_default();
        *count += 1;
        if *count > 1 {
            a.id = format!("{}_{count}", a.id);
        }
    }
    actions
}
