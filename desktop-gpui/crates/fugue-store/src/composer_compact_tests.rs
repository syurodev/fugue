//! Compact: offered and blocked as the host says, one request per press, the input's text and files left alone.

use fugue_hostlink::{ComposerCommand, SessionComposer};

use crate::composer_model::{ComposerState, Op, Target};
use crate::composer_tests::{failure, host_in, open_with};

fn offered(why: &str) -> ComposerState {
    open_with(SessionComposer { compaction: Some(why.into()), ..host_in("ready", "") })
}

#[test]
fn it_is_offered_and_blocked_only_as_the_host_says() {
    let none = open_with(host_in("ready", ""));
    assert_eq!(none.compaction(), None);
    assert_eq!(offered("").compaction(), Some(None));
    let mut blocked = offered("Wait for the turn to finish.");
    assert_eq!(blocked.compaction(), Some(Some("Wait for the turn to finish.")));
    assert!(blocked.compact("k1").is_none());
    let stopped = open_with(SessionComposer { stopped: true, compaction: Some(String::new()), ..host_in("detached", "") });
    assert_eq!(stopped.compaction(), None);
}

#[test]
fn one_press_sends_once_and_a_slow_answer_repeats_the_same_call() {
    let mut c = offered("");
    let Some(ComposerCommand::Compact { command_id, session_id }) = c.compact("k1") else { panic!("no request") };
    assert_eq!((command_id.as_str(), session_id.as_str()), ("k1", "s1"));
    assert!(c.compact("k2").is_none(), "a double click");
    assert!(matches!(c.compaction(), Some(Some(_))));
    // Typing or pasting on changes nothing of what the repeat is.
    c.typed_over("s1", "a draft");
    assert!(c.add_paste(&"log line\n".repeat(300)));
    let effect = c.on_written(Op::Compact, "s1", Err(failure("deadline_exceeded")));
    assert!(matches!(effect.resend, Some(ComposerCommand::Compact { ref command_id, .. }) if command_id == "k1"));
    assert!(c.compact("k3").is_none());
}

#[test]
fn a_press_leaves_the_text_and_shows_a_failure() {
    for answer in [Ok(()), Err(failure("vendor.session_state"))] {
        let mut c = offered("");
        c.keep_text("s1", "half a sentence".into());
        assert!(c.add_paste(&"log line\n".repeat(300)));
        assert!(c.compact("k1").is_some());
        c.on_line("s1", "Wait for the turn to finish.".into());
        let failed = answer.is_err();
        let effect = c.on_written(Op::Compact, "s1", answer);
        assert!(effect.clear.is_none() && effect.restore.is_none() && effect.sent_held.is_none());
        assert_eq!(c.stash.get("s1").map(String::as_str), Some("half a sentence"));
        assert_eq!(c.pastes().len(), 1, "what is attached stays");
        assert_eq!(c.target(), &Target::Session("s1".into()));
        assert_eq!(c.failure_line(None), failed.then_some("Wait for the turn to finish."));
        assert_eq!(c.compaction(), Some(None), "it can be pressed again");
    }
}
