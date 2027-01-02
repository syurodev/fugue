//! The fixed words of the frames about an agent's request (FUG-515): the banner of a page it opened or filled, and the
//! question asked before one of its drafts is shown. What does not come from here is who asks, the session label the
//! host made, and at a place the names of the fields that moved, which the host's registry or the module gave; the
//! caller hands both over as clean lines. No title or value of a request is ever put into a sentence.

use crate::agent_requests::AskReason;

/// What a question's refusal button says.
pub const KEEP_MINE: &str = "Keep mine";
/// The line shown when saving would drop a stored secret, and when it would drop several.
pub const SECRET_DROPPED: &str = "The saved secret will be removed: it would go somewhere new.";
pub const SECRETS_DROPPED: &str = "The saved secrets will be removed: they would go somewhere new.";
/// The caption over the changed fields that decide where the stored secret is sent, or as whom.
pub const ENDPOINT_MARK: &str = "Where the secret is sent";
/// The caption over the lists that nobody gave that role, and that may decide it.
pub const MAY_MOVE_MARK: &str = "May change where the secret is sent";
/// The caption over the changed fields that decide what is trusted.
pub const TRUST_ANCHOR_MARK: &str = "What is trusted";
/// The caption over the rest, where one of the captions above is there too.
pub const OTHER_MARK: &str = "Other changes";
/// Under a field that stands with what is trusted and decides where the secret is sent as well.
pub const ALSO_SENT_NOTE: &str = "Also decides where the secret is sent";

/// That saving drops `secrets` stored secrets; `None` for none. `changed` names the fields that moved, for a place,
/// which has no table to show them.
pub fn secret_words(secrets: usize, changed: &[String]) -> Option<String> {
    let words = match secrets {
        0 => return None,
        1 => SECRET_DROPPED,
        _ => SECRETS_DROPPED,
    };
    if changed.is_empty() {
        return Some(words.to_owned());
    }
    Some(format!("{} ({}).", words.trim_end_matches('.'), changed.join(", ")))
}

fn named(who: &str) -> &str {
    if who.trim().is_empty() {
        "An agent"
    } else {
        who
    }
}

/// The banner of a page the agent opened, or, `filled`, put values into: to be saved, or, at a `place`, to be run.
pub fn banner_words(who: &str, filled: bool, place: bool) -> String {
    let who = named(who);
    match (filled, place) {
        (false, _) => format!("{who} opened this."),
        (true, false) => format!("{who} filled this form. Check it before you save."),
        (true, true) => format!("{who} filled this in. Check it before you run it."),
    }
}

/// Under the question or banner of a draft that took the place of another.
pub fn newer_words(who: &str) -> String {
    format!("{} sent a newer draft.", named(who))
}

/// When a screen would not take what was asked for.
pub fn refused_words(who: &str, filled: bool) -> String {
    let who = named(who);
    if filled {
        format!("{who}'s draft could not be filled in.")
    } else {
        format!("What {who} asked for could not be shown.")
    }
}

/// The question asked for `reason`, before a draft (`filled`) or an open is shown. `workspace` is the name, as one
/// short line, of the workspace the request is for, where the app knows it.
pub fn question_words(who: &str, reason: AskReason, filled: bool, workspace: Option<&str>) -> String {
    let who = named(who);
    let workspace = workspace.filter(|name| !name.trim().is_empty());
    if only_elsewhere(reason) {
        return match (workspace, filled) {
            (Some(name), true) => format!("Switch to {name} to show {who}'s draft?"),
            (Some(name), false) => format!("Switch to {name} to open what {who} asked for?"),
            (None, true) => format!("Switch to {who}'s workspace to show its draft?"),
            (None, false) => format!("Switch to {who}'s workspace to open what it asked for?"),
        };
    }
    let asked = match (filled, reason.unsaved, reason.saved_item) {
        (false, ..) => format!("Open what {who} asked for in place of your unsaved changes?"),
        (true, true, true) => format!("Replace your unsaved changes and let {who} change this saved item?"),
        (true, false, true) => format!("Let {who} change this saved item?"),
        (true, ..) => format!("Replace your unsaved changes with {who}'s draft?"),
    };
    match reason.elsewhere {
        true => format!("{asked} This switches to {}.", workspace.unwrap_or("its workspace")),
        false => asked,
    }
}

fn only_elsewhere(reason: AskReason) -> bool {
    reason.elsewhere && !reason.unsaved && !reason.saved_item
}

/// What the button that says yes is called.
pub fn yes_label(reason: AskReason, filled: bool) -> &'static str {
    if only_elsewhere(reason) {
        "Switch"
    } else if filled {
        "Replace"
    } else {
        "Open"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_case_has_its_own_words() {
        let reason = |unsaved, saved_item| AskReason { unsaved, saved_item, elsewhere: false };
        let away = |unsaved| AskReason { unsaved, saved_item: false, elsewhere: true };
        assert_eq!(banner_words("Claude 2", false, false), "Claude 2 opened this.");
        assert_eq!(banner_words("Claude 2", true, false), "Claude 2 filled this form. Check it before you save.");
        assert_eq!(banner_words("Claude 2", true, true), "Claude 2 filled this in. Check it before you run it.");
        assert_eq!(banner_words("  ", false, false), "An agent opened this.");
        assert_eq!(newer_words("Claude 2"), "Claude 2 sent a newer draft.");
        assert_eq!(refused_words("Claude 2", true), "Claude 2's draft could not be filled in.");
        assert_eq!(refused_words("Claude 2", false), "What Claude 2 asked for could not be shown.");
        let asked = [
            question_words("Claude 2", reason(true, false), true, None),
            question_words("Claude 2", reason(false, true), true, None),
            question_words("Claude 2", reason(true, true), true, None),
            question_words("Claude 2", reason(true, false), false, None),
        ];
        assert_eq!(asked[0], "Replace your unsaved changes with Claude 2's draft?");
        assert_eq!(asked[1], "Let Claude 2 change this saved item?");
        assert_eq!(asked[2], "Replace your unsaved changes and let Claude 2 change this saved item?");
        assert_eq!(asked[3], "Open what Claude 2 asked for in place of your unsaved changes?");
        let labels = |asked| (yes_label(asked, true), yes_label(asked, false));
        assert_eq!(labels(reason(true, false)), ("Replace", "Open"));
        assert_eq!((labels(away(false)), labels(away(true))), (("Switch", "Switch"), ("Replace", "Open")));
        let words = |unsaved, filled, name| question_words("Claude 2", away(unsaved), filled, name);
        assert_eq!(words(false, true, Some("acme-web")), "Switch to acme-web to show Claude 2's draft?");
        assert_eq!(words(false, false, Some("acme-web")), "Switch to acme-web to open what Claude 2 asked for?");
        assert_eq!(words(false, true, None), "Switch to Claude 2's workspace to show its draft?");
        assert_eq!(words(false, false, Some(" ")), "Switch to Claude 2's workspace to open what it asked for?");
        let both = "Replace your unsaved changes with Claude 2's draft? This switches to";
        assert_eq!(words(true, true, Some("acme-web")), format!("{both} acme-web."));
        assert_eq!(words(true, true, None), format!("{both} its workspace."));
        let changed = ["Host".to_owned(), "Port".to_owned()];
        assert_eq!(secret_words(0, &changed), None);
        assert_eq!(secret_words(1, &[]).as_deref(), Some(SECRET_DROPPED));
        let named = "The saved secrets will be removed: they would go somewhere new (Host, Port).";
        assert_eq!(secret_words(2, &changed).as_deref(), Some(named));
    }
}
