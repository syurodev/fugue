//! The fixed words of the frames about an agent's request (FUG-515): the banner of a page it opened or filled, and the
//! question asked before one of its drafts is shown. The only part of them that does not come from here is who asks:
//! the session label the host made, which the caller hands over as one clean line. No word of a request's content is
//! ever put into a frame.

use crate::agent_requests::AskReason;

/// What a question's refusal button says.
pub const KEEP_MINE: &str = "Keep mine";
/// The line shown when saving would drop a stored secret, and when it would drop several.
pub const SECRET_DROPPED: &str = "The saved secret will be removed, because where it is sent has changed.";
pub const SECRETS_DROPPED: &str = "The saved secrets will be removed, because where they are sent has changed.";
/// The mark of a field that decides where the stored secret is sent, or as whom.
pub const ENDPOINT_MARK: &str = "Decides where the secret is sent";
/// The mark of a list that nobody gave that role, and that may decide it.
pub const MAY_MOVE_MARK: &str = "May change where the secret is sent";
/// The mark of a field that decides what is trusted.
pub const TRUST_ANCHOR_MARK: &str = "Trust anchor changed";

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

/// The question asked for `reason`, before a draft (`filled`) or an open is shown.
pub fn question_words(who: &str, reason: AskReason, filled: bool) -> String {
    let who = named(who);
    match (filled, reason.unsaved, reason.saved_item) {
        (false, ..) => format!("Open what {who} asked for in place of your unsaved changes?"),
        (true, true, true) => format!("Replace your unsaved changes and let {who} change this saved item?"),
        (true, false, true) => format!("Let {who} change this saved item?"),
        (true, ..) => format!("Replace your unsaved changes with {who}'s draft?"),
    }
}

/// What the button that says yes is called.
pub fn yes_label(filled: bool) -> &'static str {
    if filled {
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
        let reason = |unsaved, saved_item| AskReason { unsaved, saved_item };
        assert_eq!(banner_words("Claude 2", false, false), "Claude 2 opened this.");
        assert_eq!(banner_words("Claude 2", true, false), "Claude 2 filled this form. Check it before you save.");
        assert_eq!(banner_words("Claude 2", true, true), "Claude 2 filled this in. Check it before you run it.");
        assert_eq!(banner_words("  ", false, false), "An agent opened this.");
        assert_eq!(newer_words("Claude 2"), "Claude 2 sent a newer draft.");
        assert_eq!(refused_words("Claude 2", true), "Claude 2's draft could not be filled in.");
        assert_eq!(refused_words("Claude 2", false), "What Claude 2 asked for could not be shown.");
        let asked = [
            question_words("Claude 2", reason(true, false), true),
            question_words("Claude 2", reason(false, true), true),
            question_words("Claude 2", reason(true, true), true),
            question_words("Claude 2", reason(true, false), false),
        ];
        assert_eq!(asked[0], "Replace your unsaved changes with Claude 2's draft?");
        assert_eq!(asked[1], "Let Claude 2 change this saved item?");
        assert_eq!(asked[2], "Replace your unsaved changes and let Claude 2 change this saved item?");
        assert_eq!(asked[3], "Open what Claude 2 asked for in place of your unsaved changes?");
        assert_eq!((yes_label(true), yes_label(false)), ("Replace", "Open"));
    }
}
