//! Stop while a Send is on its way (FUG-696): when it is offered, what each answer leaves behind, and the sentences.

use std::time::Duration;

use fugue_hostlink::{ComposerCommand, Handle, SessionComposer};
use gpui::{AppContext as _, Entity, TestAppContext};

use crate::composer::ComposerStore;
use crate::composer_model::{ComposerState, Op};
use crate::composer_stop::{OFFER_LIMIT, STOP_AFTER};
use crate::composer_tests::{failure, host_in, open, open_draft, open_with};
use crate::composer_words::{failure_text, STOP_CANCELED, STOP_TOO_EARLY};

/// A Send of `s1` that has been on its way long enough.
fn sending() -> ComposerState {
    let mut c = open("ready", "");
    assert!(c.submit("hello", "send-1").is_some());
    assert!(c.departed("s1", "send-1"));
    c.send_is_slow("s1", "send-1");
    c
}

#[test]
fn stop_is_offered_for_a_slow_send_and_sends_one_interrupt() {
    let mut c = sending();
    assert!(c.stoppable() && !c.working());
    assert!(!open("ready", "").stoppable(), "another window sent nothing");
    assert!(matches!(c.interrupt("stop-1"), Some(ComposerCommand::Interrupt { session_id, .. }) if session_id == "s1"));
    assert!(c.stopping());
    assert!(c.interrupt("stop-2").is_none(), "one at a time");
    c.on_written(Op::Interrupt, "s1", Ok(()));
    assert!(!c.stopping() && c.error().is_none());
    // The host held the message back: the text stays and the sentence says why.
    c.on_written(Op::Send, "s1", Err(failure("canceled")));
    assert!(!c.stoppable());
    assert_eq!(c.error(), Some("canceled"));
    assert!(failure_text("canceled").contains("stopped before it reached Claude"));
}

#[test]
fn a_send_not_yet_slow_offers_nothing() {
    let mut c = open("ready", "");
    c.submit("hello", "send-1");
    assert!(c.departed("s1", "send-1"));
    assert!(!c.stoppable() && c.interrupt("stop-1").is_none());
    // The wait of an earlier Send does not count for this one.
    c.send_is_slow("s1", "send-0");
    assert!(!c.stoppable());
}

#[test]
fn a_send_that_ends_takes_its_stop_away() {
    for result in [Ok(()), Err(failure("vendor.session_state"))] {
        let mut c = sending();
        c.on_written(Op::Send, "s1", result);
        assert!(!c.stoppable() && c.interrupt("stop-1").is_none());
    }
}

#[test]
fn a_stop_the_host_could_not_take_says_so_and_never_covers_how_the_send_went() {
    let mut c = sending();
    c.interrupt("stop-1");
    c.on_written(Op::Interrupt, "s1", Err(failure("vendor.turn_not_active")));
    assert_eq!(c.error(), Some(STOP_TOO_EARLY));
    assert!(c.stoppable(), "it can be pressed again");
    c.on_written(Op::Send, "s1", Ok(()));
    assert_eq!(c.error(), None);

    // The Send fails while the Stop is on its way: its failure stays.
    for send in ["vendor.delivery_unknown", "canceled"] {
        let mut c = sending();
        c.interrupt("stop-1");
        c.on_written(Op::Send, "s1", Err(failure(send)));
        c.on_written(Op::Interrupt, "s1", Err(failure("vendor.turn_not_active")));
        assert_eq!(c.error(), Some(send));
        assert!(!c.stopping());
    }
}

#[test]
fn a_repeat_of_a_slow_send_keeps_stop_offered() {
    let mut c = open("ready", "");
    let command = c.submit("hello", "send-1").unwrap();
    c.remember(&command);
    c.departed("s1", "send-1");
    c.send_is_slow("s1", "send-1");
    // The host answers that it still works: the same call goes out again under the same id.
    let effect = c.on_written(Op::Send, "s1", Err(failure("deadline_exceeded")));
    assert!(effect.resend.is_some());
    assert!(!c.departed("s1", "send-1"), "no second delivery, and no new timers");
    assert!(c.stoppable());
}

#[test]
fn a_draft_and_a_send_that_resumes_offer_no_stop() {
    let mut draft = open_draft(false);
    assert!(draft.submit("hello", "start-1").is_some());
    assert!(!draft.departed("draft:w1", "start-1") && !draft.stoppable());

    let mut stopped =
        open_with(SessionComposer { stopped: true, send_resumes: true, enter: fugue_hostlink::Enter::Send, ..host_in("detached", "") });
    assert!(stopped.submit("hello", "send-1").is_some());
    stopped.departed("s1", "send-1");
    stopped.send_is_slow("s1", "send-1");
    assert!(!stopped.stoppable());
}

#[test]
fn a_running_turn_is_stopped_as_before() {
    let mut c = open("running", "");
    assert!(c.stoppable());
    assert!(c.interrupt("stop-1").is_some());
    c.on_written(Op::Interrupt, "s1", Err(failure("vendor.turn_not_active")));
    assert_eq!(c.error(), Some("vendor.turn_not_active"), "no Send was on its way");
}

#[test]
fn a_reconnect_forgets_a_stop_pressed_early_and_keeps_the_send_that_may_arrive() {
    let mut c = sending();
    c.interrupt("stop-1");
    c.reconnected();
    assert!(!c.stopping() && !c.busy());
    assert!(c.early_stops.is_empty());
    assert!(c.stoppable(), "the host goes on delivering it");
    c.send_over("s1", "send-1");
    assert!(!c.stoppable(), "until the limit counted from when it left");

    let mut c = given_up();
    c.reconnected();
    assert!(c.stoppable());
}

#[test]
fn a_quick_send_that_a_reconnect_left_unanswered_offers_stop() {
    let mut c = open("ready", "");
    c.submit("hello", "send-1");
    c.departed("s1", "send-1");
    c.reconnected();
    assert!(c.stoppable());
}

#[test]
fn a_stop_refused_after_the_turn_was_seen_says_nothing() {
    let mut c = sending();
    c.interrupt("stop-1");
    c.on_state(2, "s1", Ok(host_in("running", "")));
    c.on_written(Op::Interrupt, "s1", Err(failure("vendor.turn_not_active")));
    assert_eq!(c.error(), None);
}

#[test]
fn the_offer_outlasts_the_hosts_snapshot_and_delivery_limits() {
    // 10 s for the start snapshot and 120 s for the delivery, one after the other.
    assert!(OFFER_LIMIT > Duration::from_secs(130));
}

#[test]
fn a_send_seen_running_is_never_offered_again() {
    // Still in flight: not after the turn, not by the slow timer, not once given up on.
    let mut c = open("ready", "");
    let command = c.submit("hello", "send-1").unwrap();
    c.remember(&command);
    c.departed("s1", "send-1");
    c.on_state(2, "s1", Ok(host_in("running", "")));
    c.on_state(3, "s1", Ok(host_in("ready", "")));
    c.send_is_slow("s1", "send-1");
    assert!(!c.stoppable());
    c.typed_over("s1", "hello again");
    c.on_written(Op::Send, "s1", Err(failure("deadline_exceeded")));
    assert!(!c.stoppable());
    c.reconnected();
    assert!(!c.stoppable());
}

#[test]
fn a_repeat_by_hand_keeps_the_delivery_and_its_limit() {
    let mut c = given_up();
    c.typed_over("s1", "hello");
    assert!(c.submit("hello", "send-2").is_some());
    assert!(!c.departed("s1", "send-1"), "the same command id is the same delivery");
    c.send_over("s1", "send-1");
    assert!(!c.stoppable());
}

#[test]
fn a_refused_stop_claims_nothing_and_its_line_goes_when_the_turn_is_seen() {
    let mut c = sending();
    c.interrupt("stop-1");
    c.on_written(Op::Interrupt, "s1", Err(failure("vendor.turn_not_active")));
    assert!(!failure_text(STOP_TOO_EARLY).contains("on its way"));
    c.on_state(2, "s1", Ok(host_in("running", "")));
    assert_eq!(c.error(), None);
}

#[test]
fn a_canceled_stop_is_not_worded_as_a_held_message() {
    let mut c = open("running", "");
    c.interrupt("stop-1");
    c.on_written(Op::Interrupt, "s1", Err(failure("canceled")));
    assert_eq!(c.error(), Some(STOP_CANCELED));
    assert!(!failure_text(STOP_CANCELED).contains("message"));
}

#[gpui::test]
fn an_adopted_send_has_a_limit_too_and_a_repeat_does_not_restart_it(cx: &mut TestAppContext) {
    let (handle, _commands) = Handle::watched();
    let store = cx.new(|_| {
        let mut store = ComposerStore::new(Some(handle));
        store.state = open("ready", "");
        store
    });
    let command = store.update(cx, |s, _| s.state.submit("hello", "send-1")).unwrap();
    store.update(cx, |s, cx| {
        s.state.remember(&command);
        // As `send_adopted` leaves it: one repeat already counted.
        s.state.inflight.get_mut("s1").unwrap().resends = 1;
        s.post(command, cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(OFFER_LIMIT / 2);
    cx.run_until_parked();
    let repeat = ComposerCommand::Send { command_id: "send-1".into(), session_id: "s1".into(), text: "hello".into(), files: Vec::new() };
    store.update(cx, |s, cx| s.post(repeat, cx));
    cx.run_until_parked();
    store.read_with(cx, |s, _| assert!(s.state.stoppable()));
    cx.executor().advance_clock(OFFER_LIMIT / 2);
    cx.run_until_parked();
    store.read_with(cx, |s, _| assert!(!s.state.stoppable(), "counted from the first departure"));
}

#[test]
fn an_unknown_delivery_is_worded_for_each_of_its_causes() {
    let text = failure_text("vendor.delivery_unknown");
    assert!(text.starts_with("Claude may have got your message."), "{text}");
    assert!(!text.contains("did not answer") && !text.contains("was stopped"));
}

fn store(cx: &mut TestAppContext) -> (Entity<ComposerStore>, ComposerCommand) {
    let store = cx.new(|_| {
        let mut store = ComposerStore::new(None);
        store.state = open("ready", "");
        store
    });
    let command = store.update(cx, |s, _| s.state.submit("hello", "send-1")).unwrap();
    (store, command)
}

#[gpui::test]
fn the_button_waits_before_it_shows(cx: &mut TestAppContext) {
    let (store, command) = store(cx);
    store.update(cx, |s, cx| s.arm_stop(&command, cx));
    cx.run_until_parked();
    cx.executor().advance_clock(STOP_AFTER - Duration::from_millis(1));
    cx.run_until_parked();
    store.read_with(cx, |s, _| assert!(!s.state.stoppable()));
    cx.executor().advance_clock(Duration::from_millis(2));
    cx.run_until_parked();
    store.read_with(cx, |s, _| assert!(s.state.stoppable()));
}

#[gpui::test]
fn a_quick_send_shows_no_button(cx: &mut TestAppContext) {
    let (store, command) = store(cx);
    store.update(cx, |s, cx| s.arm_stop(&command, cx));
    cx.run_until_parked();
    store.update(cx, |s, _| s.state.on_written(Op::Send, "s1", Ok(())));
    cx.executor().advance_clock(STOP_AFTER * 2);
    cx.run_until_parked();
    store.read_with(cx, |s, _| assert!(!s.state.stoppable()));
}

/// A Send the composer gave up on: its words were edited, so it is not repeated.
fn given_up() -> ComposerState {
    let mut c = open("ready", "");
    let command = c.submit("hello", "send-1").unwrap();
    c.remember(&command);
    c.departed("s1", "send-1");
    c.typed_over("s1", "hello again");
    c.on_written(Op::Send, "s1", Err(failure("deadline_exceeded")));
    c
}

#[test]
fn a_send_given_up_on_keeps_stop_until_the_turn_runs_or_another_write_starts() {
    let mut c = given_up();
    assert!(c.stoppable() && !c.busy());
    assert_eq!(c.stop_label(), "Stop sending");
    c.interrupt("stop-1");
    c.on_written(Op::Interrupt, "s1", Err(failure("vendor.turn_not_active")));
    assert_eq!(c.error(), Some(STOP_TOO_EARLY));

    c.on_state(2, "s1", Ok(host_in("running", "")));
    assert_eq!(c.stop_label(), "Stop the running turn");
    c.on_state(3, "s1", Ok(host_in("ready", "")));
    assert!(!c.stoppable(), "the turn it began is over");

    let mut c = given_up();
    assert!(c.submit("another", "send-2").is_some());
    assert!(!c.stoppable(), "the new Send has not been on its way long");

    let mut c = given_up();
    c.send_over("s1", "send-0");
    assert!(c.stoppable());
    c.send_over("s1", "send-1");
    assert!(!c.stoppable());
}

#[gpui::test]
fn a_send_that_leaves_arms_stop_until_the_offer_limit(cx: &mut TestAppContext) {
    let (handle, _commands) = Handle::watched();
    let store = cx.new(|_| {
        let mut store = ComposerStore::new(Some(handle));
        store.state = open("ready", "");
        store
    });
    let command = store.update(cx, |s, _| s.state.submit("hello", "send-1")).unwrap();
    store.update(cx, |s, cx| {
        s.state.remember(&command);
        s.post(command, cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(STOP_AFTER);
    cx.run_until_parked();
    store.read_with(cx, |s, _| assert!(s.state.stoppable()));
    store.update(cx, |s, _| {
        s.state.typed_over("s1", "hello again");
        s.state.on_written(Op::Send, "s1", Err(failure("deadline_exceeded")));
        assert!(s.state.stoppable());
    });
    cx.executor().advance_clock(OFFER_LIMIT - STOP_AFTER - Duration::from_millis(1));
    cx.run_until_parked();
    store.read_with(cx, |s, _| assert!(s.state.stoppable()));
    cx.executor().advance_clock(Duration::from_millis(2));
    cx.run_until_parked();
    store.read_with(cx, |s, _| assert!(!s.state.stoppable()));
}
