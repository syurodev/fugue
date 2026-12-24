//! The repeat a `deadline_exceeded` makes by itself (FUG-611): the same call under the same id, a bounded number of
//! times, and not at all once the user edits, leaves or loses the host.

use fugue_hostlink::ComposerCommand;

use crate::composer_model::{ComposerState, Op, Target};
use crate::composer_tests::{failure, host_in, open, open_draft, open_with, started};

/// The kind, id and text of a write.
fn parts(command: Option<ComposerCommand>) -> (&'static str, String, String) {
    match command {
        Some(ComposerCommand::Send { command_id, text, .. }) => ("send", command_id, text),
        Some(ComposerCommand::Steer { command_id, text, .. }) => ("steer", command_id, text),
        Some(ComposerCommand::QueuePrompt { command_id, text, .. }) => ("queue", command_id, text),
        Some(ComposerCommand::Start { command_id, text, .. }) => ("start", command_id, text),
        _ => ("none", String::new(), String::new()),
    }
}

fn sent(kind: &'static str, id: &str, text: &str) -> (&'static str, String, String) {
    (kind, id.to_owned(), text.to_owned())
}

/// Submits and remembers, as the store does.
fn go(c: &mut ComposerState, text: &str, id: &str) {
    let command = c.submit(text, id);
    assert!(command.is_some(), "the composer sends");
    if let Some(command) = &command {
        c.remember(command);
    }
}

fn late(c: &mut ComposerState, op: Op) -> Option<ComposerCommand> {
    c.on_written(op, "s1", Err(failure("deadline_exceeded"))).resend
}

#[test]
fn a_late_send_goes_out_again_as_itself_and_clears_the_draft_when_it_answers() {
    let mut c = open("ready", "");
    go(&mut c, "hello", "id1");
    // The turn started meanwhile: the host now says Steer, the repeat is still the Send.
    c.on_state(10, "s1", Ok(host_in("running", "")));
    assert_eq!(parts(late(&mut c, Op::Send)), sent("send", "id1", "hello"));
    assert!(c.busy() && c.error().is_none(), "the composer stays busy and says nothing");
    assert!(c.submit("hello", "id2").is_none(), "no second message while it repeats");
    let effect = c.on_written(Op::Send, "s1", Ok(()));
    assert_eq!(effect.clear, Some(("s1".to_owned(), "hello".to_owned())));
    assert!(effect.resend.is_none() && !c.busy());
}

#[test]
fn a_late_steer_and_a_late_queued_prompt_keep_their_kind() {
    let mut c = open("running", "");
    go(&mut c, "more", "id1");
    assert_eq!(parts(late(&mut c, Op::Steer)), sent("steer", "id1", "more"));
    let mut c = open_with(fugue_hostlink::SessionComposer { enter: fugue_hostlink::Enter::Queue, ..host_in("running", "") });
    go(&mut c, "later", "id2");
    assert_eq!(parts(late(&mut c, Op::Queue)), sent("queue", "id2", "later"));
}

#[test]
fn a_late_start_goes_out_again_under_its_id() {
    let mut c = open_draft(false);
    go(&mut c, "build", "st1");
    let effect = c.on_started("draft:w1", Err(failure("deadline_exceeded")));
    assert_eq!(parts(effect.resend), sent("start", "st1", "build"));
    assert!(c.busy() && c.error().is_none());
}

#[test]
fn after_two_repeats_the_sentence_shows_and_the_repeat_by_hand_keeps_the_id() {
    let mut c = open("ready", "");
    go(&mut c, "hello", "id1");
    assert!(late(&mut c, Op::Send).is_some() && late(&mut c, Op::Send).is_some());
    assert!(late(&mut c, Op::Send).is_none());
    assert_eq!((c.busy(), c.error()), (false, Some("deadline_exceeded")));
    assert_eq!(parts(c.submit("hello", "id2")), sent("send", "id1", "hello"));
}

#[test]
fn only_a_deadline_is_repeated_by_itself() {
    for code in ["unavailable", "vendor.capacity", "canceled"] {
        let mut c = open("ready", "");
        go(&mut c, "hello", "id1");
        assert!(c.on_written(Op::Send, "s1", Err(failure(code))).resend.is_none(), "{code}");
        assert_eq!(c.error(), Some(code));
    }
}

#[test]
fn an_edit_of_the_text_stops_the_repeat_and_trailing_space_does_not() {
    let mut c = open("ready", "");
    go(&mut c, "hello", "id1");
    c.typed_over("s1", "hello\n");
    assert!(late(&mut c, Op::Send).is_some());
    c.typed_over("s1", "hello there");
    c.typed_over("s1", "hello");
    assert!(late(&mut c, Op::Send).is_none(), "once edited it stays stopped");
    assert_eq!(c.error(), Some("deadline_exceeded"));
}

#[test]
fn something_attached_meanwhile_stops_the_repeat() {
    let mut c = open("ready", "");
    go(&mut c, "hello", "id1");
    assert!(c.add_paste(&"a".repeat(2000)));
    assert!(late(&mut c, Op::Send).is_none());
}

#[test]
fn leaving_the_session_stops_the_repeat() {
    let mut c = open("ready", "");
    go(&mut c, "hello", "id1");
    c.show(Target::Session("s2".into()), Some("s1"), "hello");
    assert!(late(&mut c, Op::Send).is_none());
}

#[test]
fn a_lost_connection_drops_the_write_and_nothing_goes_out_again() {
    let mut c = open("ready", "");
    go(&mut c, "hello", "id1");
    c.reconnected();
    assert!(late(&mut c, Op::Send).is_none());
    assert!(!c.busy() && c.error().is_none());
}

/// The draft's start answered with a late first send; the session's composer takes over.
fn handed_off(c: &mut ComposerState) -> (ComposerState, Option<ComposerCommand>) {
    let effect = c.on_started("draft:w1", Ok(started("new", "st1", Err(failure("deadline_exceeded")))));
    let Some(handoff) = effect.handoff else { panic!("the session's composer takes over") };
    let mut next = ComposerState::default();
    next.adopt(handoff);
    let command = next.take_adopted("new");
    (next, command)
}

#[test]
fn a_starts_late_first_send_is_repeated_by_the_sessions_composer() {
    let mut c = open_draft(false);
    go(&mut c, "first", "st1");
    let (mut next, command) = handed_off(&mut c);
    assert_eq!(parts(command), sent("send", "st1.send", "first"));
    next.show(Target::Session("new".into()), None, "");
    next.typed_over("new", "first");
    assert!(next.busy() && next.error().is_none());
    let again = next.on_written(Op::Send, "new", Err(failure("deadline_exceeded")));
    assert_eq!(parts(again.resend), sent("send", "st1.send", "first"));
    let effect = next.on_written(Op::Send, "new", Ok(()));
    assert_eq!(effect.clear, Some(("new".to_owned(), "first".to_owned())));
}

#[test]
fn a_starts_first_send_is_not_repeated_once_the_draft_was_edited_or_left() {
    let mut edited = open_draft(false);
    go(&mut edited, "first", "st1");
    edited.typed_over("draft:w1", "second");
    let mut left = open_draft(false);
    go(&mut left, "first", "st1");
    left.show(Target::Session("s9".into()), Some("draft:w1"), "");
    for c in [&mut edited, &mut left] {
        let (next, command) = handed_off(c);
        assert!(command.is_none() && !next.busy());
    }
}
