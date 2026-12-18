//! The composer's retries and gates as plain tests (FUG-413): a lost call repeats under its command id, unrelated writes
//! leave it be, the accepted text clears only itself, and the turns that take no steer.

use fugue_hostlink::{ComposerCommand, SessionInfo, VendorKind};

use crate::composer_model::{Action, ComposerState, Op, Target};
use crate::composer_tests::{failure, host, info, open, open_draft, started};

fn sent_id(command: Option<ComposerCommand>) -> (&'static str, String) {
    match command {
        Some(ComposerCommand::Send { command_id, .. }) => ("send", command_id),
        Some(ComposerCommand::Steer { command_id, .. }) => ("steer", command_id),
        Some(ComposerCommand::Start { command_id, .. }) => ("start", command_id),
        _ => ("none", String::new()),
    }
}

/// Submits and remembers, as the store does.
fn go(c: &mut ComposerState, text: &str, fresh: &str) -> (&'static str, String) {
    let command = c.submit(text, fresh);
    if let Some(command) = &command {
        c.remember(command);
    }
    sent_id(command)
}

#[test]
fn a_send_that_timed_out_is_repeated_as_a_send_under_its_id_even_when_the_session_now_runs() {
    let mut c = open("ready", "");
    assert_eq!(go(&mut c, "hello", "id1"), ("send", "id1".into()));
    c.on_written(Op::Send, "s1", Err(failure("deadline_exceeded")));
    // The host took the call and the turn started: the state now says Steer, but the repeat is the same Send.
    c.on_info(10, "s1", Ok(Some(info("s1", "running", ""))));
    assert_eq!(c.action(), Some(Action::Steer));
    assert!(c.can_submit("hello"));
    assert_eq!(go(&mut c, "hello", "id2"), ("send", "id1".into()));
    // Another text is another prompt: it follows the state under a new id.
    c.on_written(Op::Send, "s1", Err(failure("deadline_exceeded")));
    assert_eq!(go(&mut c, "hello again", "id3"), ("steer", "id3".into()));
}

#[test]
fn a_start_whose_first_send_timed_out_repeats_that_send_under_the_ids_the_start_made() {
    let mut c = open_draft(false);
    assert_eq!(go(&mut c, "first", "st1"), ("start", "st1".into()));
    c.on_started("draft:w1", Ok(started("new", "st1", Err(failure("deadline_exceeded")))));
    let (_, _) = c.show(Target::Session("new".into()), Some("draft:w1"), "first");
    c.on_info(3, "new", Ok(Some(info("new", "ready", ""))));
    c.on_state(4, "new", Ok(host()));
    assert_eq!(go(&mut c, "first", "fresh"), ("send", "st1.send".into()), "the same send attaches to the original");
    // A changed text is not that send: its id is not reused.
    c.on_written(Op::Send, "new", Err(failure("unavailable")));
    assert_eq!(go(&mut c, "first, edited", "fresh2"), ("send", "fresh2".into()));
}

#[test]
fn a_start_that_failed_repeats_under_its_id_whatever_the_text_now_says() {
    let mut c = open_draft(false);
    assert_eq!(go(&mut c, "one", "st1"), ("start", "st1".into()));
    c.on_started("draft:w1", Err(failure("unavailable")));
    assert_eq!(go(&mut c, "one, changed", "st2"), ("start", "st1".into()), "a start has no text in its identity");
    c.on_started("draft:w1", Err(failure("vendor.capacity")));
    assert_eq!(go(&mut c, "one", "st3"), ("start", "st3".into()), "a code the host sent is an answer");
}

#[test]
fn a_stop_a_mode_a_model_or_a_cancel_does_not_drop_a_send_waiting_to_repeat() {
    let mut c = open("running", "queued");
    assert_eq!(go(&mut c, "hello", "id1"), ("steer", "id1".into()));
    c.on_written(Op::Steer, "s1", Err(failure("unavailable")));
    assert!(c.interrupt("x").is_some());
    c.on_written(Op::Interrupt, "s1", Err(failure("vendor.capacity")));
    assert!(c.cancel_queued("y").is_some());
    c.on_written(Op::CancelQueued, "s1", Ok(()));
    assert!(c.set_mode("plan", "z").is_some());
    c.on_written(Op::SetMode, "s1", Ok(()));
    assert_eq!(go(&mut c, "hello", "id2"), ("steer", "id1".into()));
}

#[test]
fn only_the_clients_own_lost_call_codes_repeat_under_the_same_id() {
    for code in ["vendor.capacity", "host.unavailable", ""] {
        let mut c = open("ready", "");
        assert_eq!(go(&mut c, "hello", "id1").1, "id1");
        c.on_written(Op::Send, "s1", Err(failure(code)));
        assert_eq!(go(&mut c, "hello", "id2").1, "id2", "{code:?} is an answer from the host");
    }
}

#[test]
fn the_accepted_text_clears_only_that_text_so_what_was_typed_since_stays() {
    let mut c = open("ready", "");
    assert!(c.submit("hello   \n", "a").is_some());
    let effect = c.on_written(Op::Send, "s1", Ok(()));
    // The view compares its input's trimmed end with this text before it empties it.
    assert_eq!(effect.clear, Some(("s1".to_owned(), "hello".to_owned())));
    // Text typed for a session the user left, on top of the sent one, is kept.
    let mut c = open("ready", "");
    assert!(c.submit("hello", "a").is_some());
    c.show(Target::Session("s2".into()), Some("s1"), "hello and more");
    c.on_written(Op::Send, "s1", Ok(()));
    let (restored, _) = c.show(Target::Session("s1".into()), Some("s2"), "");
    assert_eq!(restored.as_deref(), Some("hello and more"));
}

#[test]
fn a_turn_waiting_for_approval_or_an_antigravity_turn_does_not_take_a_steer() {
    let waiting = open("awaiting_approval", "");
    assert_eq!((waiting.action(), waiting.blocked_reason()), (None, Some("Waiting for approval")));
    assert!(!waiting.can_submit("hi"));
    assert!(waiting.working(), "Stop is still offered");
    let mut agy = open("running", "");
    agy.on_info(9, "s1", Ok(Some(SessionInfo { vendor: Some(VendorKind::Agy), ..info("s1", "running", "") })));
    assert_eq!(agy.action(), None);
    assert!(agy.blocked_reason().is_some_and(|r| r.contains("Antigravity")));
    // Once the turn ends it sends again.
    agy.on_info(10, "s1", Ok(Some(SessionInfo { vendor: Some(VendorKind::Agy), ..info("s1", "ready", "") })));
    assert_eq!((agy.action(), agy.blocked_reason()), (Some(Action::Send), None));
}

#[test]
fn a_start_accepted_after_the_user_left_the_draft_does_not_pull_them_into_the_new_session() {
    let mut c = open_draft(false);
    assert!(c.submit("build it", "a").is_some());
    c.show(Target::Session("s9".into()), Some("draft:w1"), "");
    let effect = c.on_started("draft:w1", Ok(started("new", "a", Ok(()))));
    assert!(effect.select.is_none());
    assert_eq!(effect.clear.map(|(key, _)| key).as_deref(), Some("draft:w1"));
}
