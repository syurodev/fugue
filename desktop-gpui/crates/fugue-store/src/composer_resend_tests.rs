//! The repeat a `deadline_exceeded` makes by itself (FUG-611): the same call under the same id, a bounded number of
//! times, and not at all once the user edits, leaves or loses the host.

use fugue_hostlink::ComposerCommand;

use crate::composer_model::{ComposerState, Op, Target};
use crate::composer_tests::{failure, host_in, open, open_draft, open_with, started};

/// The kind, id, session, text and files of a write.
type Parts = (&'static str, String, String, String, usize);

fn parts(command: Option<ComposerCommand>) -> Parts {
    match command {
        Some(ComposerCommand::Send { command_id, session_id, text, files }) => ("send", command_id, session_id, text, files.len()),
        Some(ComposerCommand::Steer { command_id, session_id, text, files }) => ("steer", command_id, session_id, text, files.len()),
        Some(ComposerCommand::QueuePrompt { command_id, session_id, text, files }) => ("queue", command_id, session_id, text, files.len()),
        Some(ComposerCommand::Start { command_id, text, files, .. }) => ("start", command_id, String::new(), text, files.len()),
        Some(ComposerCommand::Resume { command_id, session_id }) => ("resume", command_id, session_id, String::new(), 0),
        _ => ("none", String::new(), String::new(), String::new(), 0),
    }
}

/// A write of `text` with no files.
fn sent(kind: &'static str, id: &str, session: &str, text: &str) -> Parts {
    (kind, id.to_owned(), session.to_owned(), text.to_owned(), 0)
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
    assert_eq!(parts(late(&mut c, Op::Send)), sent("send", "id1", "s1", "hello"));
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
    assert_eq!(parts(late(&mut c, Op::Steer)), sent("steer", "id1", "s1", "more"));
    let mut c = open_with(fugue_hostlink::SessionComposer { enter: fugue_hostlink::Enter::Queue, ..host_in("running", "") });
    go(&mut c, "later", "id2");
    assert_eq!(parts(late(&mut c, Op::Queue)), sent("queue", "id2", "s1", "later"));
}

#[test]
fn a_late_start_goes_out_again_under_its_id() {
    let mut c = open_draft(false);
    go(&mut c, "build", "st1");
    let effect = c.on_started("draft:w1", Err(failure("deadline_exceeded")));
    assert_eq!(parts(effect.resend), sent("start", "st1", "", "build"));
    assert!(c.busy() && c.error().is_none());
}

#[test]
fn after_two_repeats_the_sentence_shows_and_the_repeat_by_hand_keeps_the_id() {
    let mut c = open("ready", "");
    go(&mut c, "hello", "id1");
    assert!(late(&mut c, Op::Send).is_some() && late(&mut c, Op::Send).is_some());
    assert!(late(&mut c, Op::Send).is_none());
    assert_eq!((c.busy(), c.error()), (false, Some("deadline_exceeded")));
    assert_eq!(parts(c.submit("hello", "id2")), sent("send", "id1", "s1", "hello"));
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
fn leaving_the_session_does_not_stop_the_repeat() {
    let mut c = open("ready", "");
    go(&mut c, "hello", "id1");
    c.show(Target::Session("s2".into()), Some("s1"), "hello");
    assert_eq!(parts(late(&mut c, Op::Send)), sent("send", "id1", "s1", "hello"));
}

#[test]
fn a_late_send_does_not_hold_stop_and_a_stop_is_one_at_a_time() {
    let mut c = open("running", "");
    go(&mut c, "more", "id1");
    assert!(late(&mut c, Op::Steer).is_some() && c.busy() && !c.stopping());
    assert!(c.interrupt("stop1").is_some(), "Stop goes beside the steer");
    assert!(c.stopping() && c.interrupt("stop2").is_none());
    c.on_written(Op::Interrupt, "s1", Ok(()));
    assert!(!c.stopping() && c.busy(), "the steer is still in flight");
}

#[test]
fn a_late_resume_goes_out_again_under_its_id_whatever_is_typed_or_attached() {
    let mut host = fugue_hostlink::SessionComposer { stopped: true, ..host_in("closed", "") };
    host.session.resumable = true;
    let mut c = open_with(host);
    assert!(c.resume("r1").is_some());
    c.typed_over("s1", "next message");
    assert!(c.add_paste(&"a".repeat(2000)));
    assert_eq!(parts(late(&mut c, Op::Resume)), sent("resume", "r1", "s1", ""));
    assert!(late(&mut c, Op::Resume).is_some() && late(&mut c, Op::Resume).is_none());
}

#[test]
fn after_an_edit_the_sentence_no_longer_offers_to_check() {
    let mut c = open("ready", "");
    go(&mut c, "hello", "id1");
    while late(&mut c, Op::Send).is_some() {}
    assert!(c.failure_line(Some("hello\n")).is_some_and(|line| line.contains("Send again to check")));
    assert!(c.failure_line(None).is_some_and(|line| line.contains("Send again to check")));
    assert!(c.failure_line(Some("hello there")).is_some_and(|line| line.contains("send another one")));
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
    let (_, command) = next.adopt(handoff);
    (next, command)
}

#[test]
fn a_starts_late_first_send_is_repeated_by_the_sessions_composer() {
    let mut c = open_draft(false);
    go(&mut c, "first", "st1");
    let (mut next, command) = handed_off(&mut c);
    assert_eq!(parts(command), sent("send", "st1.send", "new", "first"));
    next.show(Target::Session("new".into()), None, "");
    next.typed_over("new", "first");
    assert!(next.busy() && next.error().is_none());
    let again = next.on_written(Op::Send, "new", Err(failure("deadline_exceeded")));
    assert_eq!(parts(again.resend), sent("send", "st1.send", "new", "first"));
    let effect = next.on_written(Op::Send, "new", Ok(()));
    assert_eq!(effect.clear, Some(("new".to_owned(), "first".to_owned())));
}

/// The session is on screen before the hand-off: its input is left alone until the repeat has failed.
#[test]
fn text_held_back_from_a_shown_session_returns_only_when_the_repeat_fails() {
    for (result, restored) in [(Ok(()), None), (Err(failure("unavailable")), Some(("new".to_owned(), "first".to_owned())))] {
        let mut c = open_draft(false);
        go(&mut c, "first", "st1");
        let effect = c.on_started("draft:w1", Ok(started("new", "st1", Err(failure("deadline_exceeded")))));
        let mut next = ComposerState::default();
        next.show(Target::Session("new".into()), None, "");
        let (text, command) = next.adopt(effect.handoff.unwrap_or_else(|| panic!("a hand-off")));
        assert!(text.is_none() && command.is_some());
        next.typed_over("new", "something else");
        let failed = result.is_err();
        let answer = next.on_written(Op::Send, "new", result);
        assert_eq!(answer.restore, restored);
        assert_eq!(next.error().is_some(), failed);
    }
}

#[test]
fn a_starts_first_send_is_not_repeated_once_the_draft_or_its_files_changed() {
    let mut edited = open_draft(false);
    go(&mut edited, "first", "st1");
    edited.typed_over("draft:w1", "second");
    let mut attached = open_draft(false);
    go(&mut attached, "first", "st1");
    assert!(attached.add_paste(&"a".repeat(2000)));
    for c in [&mut edited, &mut attached] {
        let (next, command) = handed_off(c);
        assert!(command.is_none() && !next.busy());
    }
}

/// No session composer exists for a draft the user left, so the start itself goes out again.
#[test]
fn a_start_left_behind_repeats_the_start_for_its_late_first_send() {
    let mut c = open_draft(false);
    go(&mut c, "first", "st1");
    c.show(Target::Session("s9".into()), Some("draft:w1"), "first");
    let effect = c.on_started("draft:w1", Ok(started("new", "st1", Err(failure("deadline_exceeded")))));
    assert_eq!(parts(effect.resend), sent("start", "st1", "", "first"));
    assert!(effect.handoff.is_none() && effect.select.is_none());
}

fn send_id(command: &Option<ComposerCommand>) -> (String, String) {
    match command {
        Some(ComposerCommand::Start { command_id, send_id, .. }) => (command_id.clone(), send_id.clone()),
        _ => panic!("a start"),
    }
}

/// The first send's id goes again only with the same prompt and files: under an old id the host would answer with the
/// old outcome and drop what changed. The start's own id always stays.
#[test]
fn a_repeated_start_reuses_the_first_sends_id_only_for_the_same_prompt_and_files() {
    let cases: [(&str, bool, bool); 3] = [("build", false, true), ("build it", false, false), ("build", true, false)];
    for (text, attach, same) in cases {
        let mut c = open_draft(false);
        go(&mut c, "build", "st1");
        c.on_started("draft:w1", Err(failure("unavailable")));
        if attach {
            assert!(c.add_paste(&"a".repeat(2000)));
        }
        let again = c.submit(text, "st2");
        let expected = if same { "st1.send" } else { "st2.send" };
        assert_eq!(send_id(&again), ("st1".to_owned(), expected.to_owned()), "{text} {attach}");
    }
}

/// A control or a resume carries no message, so nothing is offered to be sent again.
#[test]
fn a_late_call_without_a_message_says_it_may_still_apply() {
    let mut c = open("running", "");
    assert!(c.interrupt("s").is_some());
    c.on_written(Op::Interrupt, "s1", Err(failure("deadline_exceeded")));
    assert!(c.failure_line(None).is_some_and(|line| line.contains("may still apply")));
}
