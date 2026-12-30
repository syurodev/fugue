use fugue_hostlink::{ComposerCommand, RpcFailure, Started, MAX_PROMPT_BYTES};

use super::*;
use crate::composer_model::{Op, Target};
use crate::composer_tests::{open, open_draft};
use crate::composer_words::PROMPT_TOO_LONG;

fn long(line: &str) -> String {
    vec![line; LONG_PASTE_MIN_LINES].join("\n")
}

fn text_of(command: &ComposerCommand) -> (&str, &str) {
    match command {
        ComposerCommand::Send { command_id, text, .. }
        | ComposerCommand::Steer { command_id, text, .. }
        | ComposerCommand::QueuePrompt { command_id, text, .. }
        | ComposerCommand::Start { command_id, text, .. } => (command_id, text),
        _ => ("", ""),
    }
}

fn lost() -> RpcFailure {
    RpcFailure { code: "unavailable".into() }
}

#[test]
fn the_threshold_is_two_thousand_characters_or_twenty_five_lines() {
    assert!(!is_long_paste(&"a".repeat(1999)));
    assert!(is_long_paste(&"a".repeat(2000)));
    assert!(!is_long_paste(&vec!["x"; 24].join("\n")));
    assert!(is_long_paste(&vec!["x"; 25].join("\n")));
    assert!(!ComposerState::default().add_paste(&long("x")), "no target, no chip");
}

#[test]
fn a_chip_is_sent_after_the_typed_words_and_leaves_only_when_the_host_took_it() {
    let mut state = open("ready", "");
    assert!(!state.add_paste("short"));
    assert!(state.add_paste(&long("log")));
    let command = state.submit("look:", "c1").expect_command();
    assert_eq!(text_of(&command).1, format!("look:\n\n{}", long("log")));
    // A second paste while the write is out is not part of it.
    assert!(state.add_paste(&long("later")));
    let effect = state.on_written(Op::Send, "s1", Ok(()));
    assert_eq!(effect.clear, Some(("s1".into(), "look:".into())), "the field is cleared of what was typed");
    assert_eq!(state.pastes().len(), 1);
    assert!(state.pastes()[0].text.starts_with("later"));
}

#[test]
fn a_chip_alone_is_a_prompt_and_a_lost_send_repeats_under_the_same_id() {
    let mut state = open("ready", "");
    state.add_paste(&long("log"));
    assert!(state.can_submit(""));
    let first = state.submit("", "c1").expect_command();
    state.remember(&first);
    state.on_written(Op::Send, "s1", Err(lost()));
    assert_eq!(state.pastes().len(), 1, "a failure keeps the chip");
    let again = state.submit("", "c2").expect_command();
    assert_eq!(text_of(&again), ("c1", long("log").as_str()));
    state.on_written(Op::Send, "s1", Err(lost()));
    let first_chip = state.pastes()[0].id;
    state.tray_mut("s1").remove(first_chip);
    state.add_paste(&long("other"));
    let other = state.submit("", "c3").expect_command();
    assert_eq!(text_of(&other).0, "c3", "another text is another command");
}

#[test]
fn chips_count_toward_the_prompt_limit() {
    let mut state = open("ready", "");
    let half = "a".repeat(MAX_PROMPT_BYTES / 2);
    assert!(state.add_paste(&half));
    assert!(state.add_paste(&half));
    assert!(state.submit("", "c1").is_none());
    assert_eq!(state.error(), Some(PROMPT_TOO_LONG));
    assert_eq!(state.pastes().len(), 2);
    assert!(!state.add_paste(&"a".repeat(MAX_PROMPT_BYTES + 1)), "one that can never go stays in the field");
}

#[test]
fn a_new_session_sends_its_chip_and_hands_it_on_when_the_first_send_fails() {
    let mut state = open_draft(false);
    state.add_paste(&long("log"));
    let start = state.submit("first", "c1").expect_command();
    let full = format!("first\n\n{}", long("log"));
    assert_eq!(text_of(&start).1, full);
    state.remember(&start);
    let effect =
        state.on_started("draft:w1", Ok(Started { session_id: "n".into(), send_id: "c1.send".into(), sent: Err(lost()), said: None }));
    let Some(handoff) = effect.handoff else { panic!("no hand-off") };
    assert_eq!(handoff.text, "first");
    let mut session = ComposerState::default();
    session.show(Target::Session("n".into()), None, "");
    session.on_state(1, "n", Ok(crate::composer_tests::host_in("ready", "")));
    session.adopt(handoff);
    assert_eq!(session.pastes().len(), 1);
    let retry = session.submit("first", "c2").expect_command();
    assert_eq!(text_of(&retry).1, full);
    assert_ne!(text_of(&retry).0, "c2", "the first send's own id repeats");
}

/// For a host that takes no references the paths are text: after what was typed and after the long pastes.
#[test]
fn fallback_paths_stand_after_the_long_pastes() {
    let scratch = crate::attach_read::tests::Scratch::new();
    let mut state = open("ready", "");
    state.add_paste(&long("log"));
    state.tray_mut("s1").prepare();
    state.tray_mut("s1").offered(crate::dropped_paths::look(scratch.picked(&["a.txt"])).files);
    let path = scratch.0.join("a.txt").display().to_string();
    let command = state.submit("first", "c1").expect_command();
    let text = text_of(&command).1;
    assert!(text.starts_with(&format!("first\n\n{}\n", long("log"))) && text.contains(&path), "{text}");
    assert!(text.ends_with("a.txt") || text.ends_with("a.txt'"), "{text}");
}

trait Expect {
    fn expect_command(self) -> ComposerCommand;
}

impl Expect for Option<ComposerCommand> {
    fn expect_command(self) -> ComposerCommand {
        match self {
            Some(command) => command,
            None => panic!("no command"),
        }
    }
}

#[test]
fn chips_stay_with_their_session_across_a_switch_and_a_dropped_pane() {
    let mut state = open("ready", "");
    state.add_paste(&long("log"));
    state.show(Target::Session("t".into()), Some("s1"), "typed");
    assert!(state.pastes().is_empty());
    state.show(Target::Session("s1".into()), Some("t"), "");
    assert_eq!(state.pastes().len(), 1);
    let Some(handoff) = state.take_handoff("s1", "typed".into()) else { panic!("a chip is handed on") };
    let mut next = ComposerState::default();
    next.adopt(handoff);
    next.show(Target::Session("s1".into()), None, "");
    assert_eq!(next.pastes().len(), 1);
    assert!(!format!("{:?}", next.pastes()[0]).contains("log"));
}
