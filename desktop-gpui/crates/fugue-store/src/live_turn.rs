//! The host's words about a running turn (FUG-559, FUG-711), with no GPUI: "Requesting…" and its thinking tokens. The
//! host words them (`ComposerSession.activity_label`, `activity_thinking_tokens_label`); the transcript decides where
//! they show: the words where the first row of the turn will come, the token count beside a thought's title.

use fugue_hostlink::SessionInfo;

use crate::composer_model::is_working;

/// Whether the host says the turn waits for the user to answer.
pub fn awaits_user(info: &SessionInfo) -> bool {
    info.state == "awaiting_approval"
}

/// The longest label drawn, in characters; the host caps it too, so this only guards a host that does not.
const LABEL_MAX: usize = 64;

fn capped(label: &str) -> String {
    if label.chars().count() <= LABEL_MAX {
        return label.to_owned();
    }
    label.chars().take(LABEL_MAX - 1).chain(std::iter::once('\u{2026}')).collect()
}

/// What the host says about the running turn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveTurn {
    /// "Requesting…" and its kin, the host's words. Empty when the host sent none.
    pub label: String,
    /// "1,234 thinking tokens", the host's words. Empty while the count is 0.
    pub tokens: String,
}

impl LiveTurn {
    /// The live turn of a session's facts: `None` while no turn runs or the host has nothing to say about it.
    pub fn of(info: &SessionInfo) -> Option<Self> {
        if !is_working(&info.state) {
            return None;
        }
        // A message the vendor has not taken is said by the composer's banner and the message's chip: not here too.
        let label = if info.activity == "queued" { String::new() } else { capped(&info.activity_label) };
        let turn = Self { label, tokens: info.thinking_tokens_label.clone() };
        (!turn.label.is_empty() || !turn.tokens.is_empty()).then_some(turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(label: &str, tokens: &str) -> LiveTurn {
        LiveTurn { label: label.into(), tokens: tokens.into() }
    }

    fn info(state: &str, label: &str, tokens: &str) -> SessionInfo {
        SessionInfo { state: state.into(), activity_label: label.into(), thinking_tokens_label: tokens.into(), ..Default::default() }
    }

    #[test]
    fn nothing_shows_when_no_turn_runs() {
        assert_eq!(LiveTurn::of(&info("ready", "Requesting…", "3 thinking tokens")), None);
        assert_eq!(LiveTurn::of(&info("running", "", "")), None);
    }

    #[test]
    fn a_long_label_is_cut_to_64_characters_with_an_ellipsis() {
        let long = "x".repeat(200);
        let turn = LiveTurn::of(&info("running", &long, "")).unwrap();
        assert_eq!(turn.label.chars().count(), 64);
        assert!(turn.label.ends_with('\u{2026}'));
        let exact = "y".repeat(64);
        assert_eq!(LiveTurn::of(&info("running", &exact, "")).unwrap().label, exact);
    }

    #[test]
    fn a_running_turn_carries_the_hosts_words() {
        assert_eq!(LiveTurn::of(&info("running", "Requesting…", "")), Some(turn("Requesting…", "")));
        assert_eq!(LiveTurn::of(&info("awaiting_approval", "", "9 thinking tokens")), Some(turn("", "9 thinking tokens")));
    }

    #[test]
    fn a_queued_message_has_no_line_of_its_own() {
        let mut queued = info("running", "Queued…", "");
        queued.activity = "queued".into();
        assert_eq!(LiveTurn::of(&queued), None);
        queued.thinking_tokens_label = "9 thinking tokens".into();
        assert_eq!(LiveTurn::of(&queued), Some(turn("", "9 thinking tokens")));
    }
}
