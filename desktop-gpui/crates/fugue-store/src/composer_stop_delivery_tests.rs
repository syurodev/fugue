//! The record of each delivery (FUG-696): what ends it, what keeps it, and its limit across composers. A continuation
//! of `composer_stop_tests.rs`.

use std::time::Duration;

use fugue_hostlink::{ComposerCommand, Handle};
use gpui::{AppContext as _, TestAppContext};

use crate::composer::ComposerStore;
use crate::composer_model::Op;
use crate::composer_stop::{OFFER_LIMIT, STOP_AFTER};
use crate::composer_stop_tests::{given_up, sending};
use crate::composer_tests::{failure, host_in, open};
use crate::composer_words::{failure_text, STOP_CANCELED};

#[test]
fn a_taken_stop_leaves_nothing_to_stop() {
    let mut c = given_up();
    c.interrupt("stop-1");
    c.on_written(Op::Interrupt, "s1", Ok(()));
    assert!(!c.stoppable() && c.deliveries.is_empty());

    // Still awaited: an automatic repeat of the same delivery offers none either.
    let mut c = sending();
    c.interrupt("stop-1");
    c.on_written(Op::Interrupt, "s1", Ok(()));
    assert!(!c.stoppable() && !c.departed("s1", "send-1"));
    assert!(!c.stoppable());
}

#[test]
fn a_dropped_connection_answers_first_and_keeps_a_slow_send() {
    let mut c = sending();
    c.on_written(Op::Send, "s1", Err(failure("unavailable")));
    c.reconnected();
    assert!(c.stoppable());

    // A quick one never reached the host.
    let mut c = open("ready", "");
    c.submit("hello", "send-1");
    c.departed("s1", "send-1");
    c.on_written(Op::Send, "s1", Err(failure("unavailable")));
    c.reconnected();
    assert!(!c.stoppable());
}

#[test]
fn a_repeat_by_hand_after_the_limit_has_a_limit_of_its_own() {
    let mut c = given_up();
    c.send_over("s1", "send-1");
    c.typed_over("s1", "hello");
    assert!(c.submit("hello", "send-2").is_some());
    assert!(c.departed("s1", "send-1"), "a new departure, whose timers are armed");
    c.send_is_slow("s1", "send-1");
    assert!(c.stoppable());
}

#[gpui::test]
fn a_composer_let_go_hands_the_send_on_with_its_limit(cx: &mut TestAppContext) {
    let (handle, _commands) = Handle::watched();
    let old = cx.new(|_| {
        let mut store = ComposerStore::new(Some(handle.clone()));
        store.state = open("ready", "");
        store
    });
    let command = old.update(cx, |s, _| s.state.submit("hello", "send-1")).unwrap();
    old.update(cx, |s, cx| {
        s.state.remember(&command);
        s.post(command, cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(STOP_AFTER);
    cx.run_until_parked();
    let handoff = old.update(cx, |s, _| {
        s.state.typed_over("s1", "hello again");
        s.state.on_written(Op::Send, "s1", Err(failure("deadline_exceeded")));
        s.leave("s1", String::new())
    });
    drop(old);
    let new = cx.new(|_| {
        let mut store = ComposerStore::new(Some(handle));
        store.state = open("ready", "");
        store
    });
    if let Some(handoff) = handoff {
        new.update(cx, |s, cx| s.adopt(handoff, cx));
    }
    new.read_with(cx, |s, _| assert!(s.state.stoppable()));
    cx.executor().advance_clock(OFFER_LIMIT - STOP_AFTER - Duration::from_millis(1));
    cx.run_until_parked();
    new.read_with(cx, |s, _| assert!(s.state.stoppable()));
    cx.executor().advance_clock(Duration::from_millis(2));
    cx.run_until_parked();
    new.read_with(cx, |s, _| assert!(!s.state.stoppable(), "the limit it left with"));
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
fn a_send_alone_is_enough_to_hand_on() {
    let mut c = sending();
    c.reconnected();
    assert!(c.error().is_none());
    assert!(c.take_handoff("s1", String::new()).is_some());
    assert!(!c.stoppable(), "it went with the hand-off");
}
