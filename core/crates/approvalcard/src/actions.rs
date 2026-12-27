//! The answer buttons: which there are, their order, their labels and how loud each one is. The
//! port of `approval_card_actions.go`.

use std::collections::{HashMap, HashSet};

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
    // A grant of memory writes reaches verified entries too: allowing once stays the loud one.
    let memory_write = view.tool == "fugue_memory_write";
    let wide_careful = careful || relayed || unknown_risk || memory_write;
    let mut actions = Vec::new();
    if relayed {
        for option in &view.options {
            let kind = option_action(option);
            let twin = view.options.iter().filter(|other| option_action(other) == kind).count() > 1;
            actions.push(relayed_action(option, twin, card));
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
            granted.explanation = card.show(escape_marked(&view.grant_scope_label, EXPLAIN_MAX_BYTES, true));
            actions.push(granted);
        }
        if offered("denied") {
            actions.push(action("deny", "denied"));
        }
    }
    finish(actions, careful, wide_careful)
}

fn relayed_action(option: &ViewOption, twin: bool, card: &mut ApprovalCard) -> CardAction {
    let kind = option_action(option);
    let mut shown = action(kind, "answered");
    shown.option_id = option.id.clone();
    // The vendor's words on a grant wider than once or on an unknown option. A bare protocol
    // kind is not prose.
    if matches!(kind, "allow_turn" | "allow_session" | "allow_always" | "other") && protocol_kind(&option.description).is_none() {
        shown.explanation = card.show(escape_marked(&option.description, EXPLAIN_MAX_BYTES, true));
    }
    if kind == "other" {
        let mut theirs = option.label.trim().to_string();
        if theirs.is_empty() {
            theirs = option.id.clone();
        } else if takes_our_label(&theirs) {
            theirs = format!("{theirs} ({})", option.id);
        }
        shown.label = card.show(escape_marked(&theirs, SHORT_MAX_BYTES, true));
    } else if twin && !option.label.trim().is_empty() || says_more(option, kind) {
        // Two options of one kind, or one that asks for more than its kind says, read apart.
        let both = format!("{} ({})", label(kind), option.label.trim());
        shown.label = card.show(escape_marked(&both, SHORT_MAX_BYTES, true));
    }
    shown
}

/// Whether the vendor's words for a known option are other than ours and its id.
fn says_more(option: &ViewOption, kind: &str) -> bool {
    let theirs = option.label.trim().to_lowercase();
    !theirs.is_empty() && theirs != label(kind).to_lowercase() && theirs != option.id.to_lowercase()
}

/// Whether an option of no known kind calls itself what a known one is called.
fn takes_our_label(theirs: &str) -> bool {
    let ours = ["allow_once", "allow_turn", "allow_session", "allow_always", "deny", "deny_always", "cancel"];
    let read = spaced(theirs);
    ours.iter().any(|kind| label(kind).eq_ignore_ascii_case(&read))
}

/// A label as it is read: runs of blanks show as one.
fn spaced(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Numbers a label that reads as an earlier one, or as one of `taken`: labels that differ only
/// after the cut, or only in their blanks, must not leave the click to a guess.
pub(crate) fn tell_apart<'a>(labels: impl Iterator<Item = &'a mut String>, taken: &[&str]) {
    let mut seen: HashSet<String> = taken.iter().map(|label| spaced(label)).collect();
    for label in labels {
        let mut number = 1;
        let mut shown = label.clone();
        while !seen.insert(spaced(&shown)) {
            number += 1;
            shown = format!("{label} ({number})");
        }
        *label = shown;
    }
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
    tell_apart(actions.iter_mut().map(|a| &mut a.label), &[]);
    actions
}
