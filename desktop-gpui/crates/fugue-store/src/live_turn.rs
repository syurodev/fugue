//! The live line of a running turn (FUG-559) and the line about subagents running between turns (FUG-592), with no
//! GPUI. The host words both (`ComposerSession.activity_label`, `activity_thinking_tokens_label` and
//! `background_agents_label`); this file only decides where they show: the live line under the last row or, when the
//! last row is a thought being written, its token count beside that thought's title.

use fugue_hostlink::SessionInfo;

use crate::composer_model::is_working;

/// Whether the host says the turn waits for the user to answer.
pub fn awaits_user(info: &SessionInfo) -> bool {
    info.state == "awaiting_approval"
}

/// The longest label the line draws, in characters; the host caps it too, so this only guards a host that does not.
const LABEL_MAX: usize = 64;

fn capped(label: &str) -> String {
    if label.chars().count() <= LABEL_MAX {
        return label.to_owned();
    }
    label.chars().take(LABEL_MAX - 1).chain(std::iter::once('\u{2026}')).collect()
}

/// The host's line about the subagents still running while no turn runs; `None` when the host sent none.
pub fn background_line(info: &SessionInfo) -> Option<String> {
    (!info.background_agents_label.is_empty()).then(|| capped(&info.background_agents_label))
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

/// Where the live turn shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    /// A line at the end of the transcript.
    pub line: Option<LiveTurn>,
    /// The thinking tokens drawn beside the last row's title (a thought), so the line does not repeat them.
    pub on_last_row: Option<String>,
}

/// Places the live turn. `last_is_thought` says the transcript's last row is a reasoning row.
pub fn place(turn: Option<&LiveTurn>, last_is_thought: bool) -> Placement {
    let Some(turn) = turn else { return Placement::default() };
    let carried = last_is_thought && !turn.tokens.is_empty();
    if carried && turn.label.is_empty() {
        return Placement { line: None, on_last_row: Some(turn.tokens.clone()) };
    }
    let line = LiveTurn { label: turn.label.clone(), tokens: if carried { String::new() } else { turn.tokens.clone() } };
    Placement { line: Some(line), on_last_row: carried.then(|| turn.tokens.clone()) }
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
        assert_eq!(place(None, true), Placement::default());
    }

    #[test]
    fn the_background_line_is_the_hosts_words_cut_to_64_characters() {
        let mut facts = info("ready", "", "");
        assert_eq!(background_line(&facts), None);
        facts.background_agents_label = "2 subagents running in the background".into();
        assert_eq!(background_line(&facts).as_deref(), Some("2 subagents running in the background"));
        facts.background_agents_label = "z".repeat(200);
        assert_eq!(background_line(&facts).unwrap().chars().count(), 64);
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

    #[test]
    fn the_line_carries_the_tokens_when_the_last_row_is_not_a_thought() {
        let placed = place(Some(&turn("Requesting…", "12 thinking tokens")), false);
        assert_eq!(placed, Placement { line: Some(turn("Requesting…", "12 thinking tokens")), on_last_row: None });
    }

    #[test]
    fn a_thought_at_the_tail_carries_the_tokens_and_the_line_drops_them() {
        let placed = place(Some(&turn("Requesting…", "12 thinking tokens")), true);
        assert_eq!(placed, Placement { line: Some(turn("Requesting…", "")), on_last_row: Some("12 thinking tokens".into()) });
    }

    #[test]
    fn a_thought_with_tokens_and_no_label_needs_no_line() {
        let placed = place(Some(&turn("", "12 thinking tokens")), true);
        assert_eq!(placed, Placement { line: None, on_last_row: Some("12 thinking tokens".into()) });
    }

    #[test]
    fn a_thought_without_tokens_leaves_the_line_alone() {
        let placed = place(Some(&turn("Queued…", "")), true);
        assert_eq!(placed, Placement { line: Some(turn("Queued…", "")), on_last_row: None });
    }
}
