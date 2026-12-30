//! Send now: a waiting message is asked for beside the actor, once, only of a vendor that offers it and only in a
//! turn the user has not stopped. It marks no turn as stopped and cancels nothing.

use std::sync::atomic::Ordering;

use fugue_platform::errcode::{Code, Error};
use fugue_transcript::MESSAGE_NOT_DELIVERED;
use fugue_vendor_contract::{turn_not_running, Init, Observation, SendNow, SlashCommand, SteerReport, TurnEnd};
use fugue_vendorstore::RecordedEvent;

use super::composer::Check;
use super::*;

/// A session with `turn-1` running, a vendor that offers Send now and the message "more" waiting in it.
async fn waiting() -> (Host, String, String) {
    let host = Host::start().await;
    host.vendor.hurry.offered.store(true, Ordering::SeqCst);
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    steer(&host, "steer-1", &session, "more").await;
    let item = messages(&host, &session).await.pop().unwrap();
    (host, session, item)
}

async fn steer(host: &Host, command: &str, session: &str, said: &str) {
    let message = ops::Message { session_id: session.to_owned(), text: said.to_owned(), attachments: Vec::new(), files: Vec::new() };
    host.service.steer_command(command, message).await.unwrap();
}

/// The item ids of the person's messages, the oldest first.
async fn messages(host: &Host, session: &str) -> Vec<String> {
    let items = host.transcripts.records().transcript(session, 0, 100).await.unwrap();
    items.into_iter().filter(|item| item.kind == "user_message").map(|item| item.id).collect()
}

async fn press(host: &Host, command: &str, session: &str, item: &str) -> Result<(), failure::Failed> {
    host.service.send_now_command(command, session, item).await
}

/// The refusal as its code and words.
fn told(refused: Result<(), failure::Failed>) -> (Code, String) {
    let failed = refused.unwrap_err();
    (failed.code, failed.message().to_owned())
}

fn not_waiting() -> (Code, String) {
    (Code::VendorSessionState, failure::NOT_WAITING.to_owned())
}

/// What the vendor says became of the message `token`.
fn taken(token: &str, turn: Option<&str>) -> Observation {
    let report = SteerReport { token: token.to_owned(), taken: turn.map(str::to_owned) };
    Observation { steer: Some(report), ..Default::default() }
}

fn ended(turn: &str, outcome: &str, failure_code: &str) -> Observation {
    let end =
        TurnEnd { turn_id: turn.to_owned(), outcome: outcome.to_owned(), failure_code: failure_code.to_owned(), ..Default::default() };
    Observation { turn_end: Some(end), ..Default::default() }
}

pub(super) fn end_of<'a>(turn: &'a str) -> impl Fn(&RecordedEvent) -> bool + 'a {
    move |event| event.kind == "VendorTurnEnded" && event.metadata.turn_id == turn
}

/// Until the actor has read what was said before this: the report of the message is in the journal's order.
async fn read(host: &Host, session: &str, item: &str) {
    while host.transcripts.records().stored_item(session, item).await.unwrap().metadata.status == "awaiting_vendor" {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_press_asks_the_vendor_once_per_command_and_marks_no_turn() {
    let (host, session, item) = waiting().await;
    for answer in [SendNow::Delivering, SendNow::NothingWaiting, SendNow::Stopped] {
        *host.vendor.hurry.answer.lock().unwrap() = Some(answer);
        press(&host, &format!("press-{answer:?}"), &session, &item).await.unwrap();
        press(&host, &format!("press-{answer:?}"), &session, &item).await.unwrap();
    }
    assert_eq!(host.vendor.controls(), ["send now turn-1 steer-1"; 3]);
    assert_eq!(host.vendor.interrupts.load(Ordering::SeqCst), 0);
    // Neither stopped nor withdrawn: the turn takes another message and ends as the vendor says.
    steer(&host, "steer-2", &session, "and this").await;
    host.vendor.emit(completed("turn-1"));
    assert_eq!(host.until(&session, end_of("turn-1")).await.metadata.outcome, "completed");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_press_while_the_first_is_out_asks_nothing_more() {
    let (host, session, item) = waiting().await;
    host.vendor.control_gate.hold();
    let (service, id, pressed) = (Arc::clone(&host.service), session.clone(), item.clone());
    let first = tokio::spawn(async move { service.send_now_command("press-1", &id, &pressed).await });
    host.vendor.control_gate.entered.notified().await;
    press(&host, "press-2", &session, &item).await.unwrap();
    host.vendor.control_gate.release();
    first.await.unwrap().unwrap();
    assert_eq!(host.vendor.controls(), ["send now turn-1 steer-1"]);
    // Once it is answered the message may be asked for again.
    press(&host, "press-3", &session, &item).await.unwrap();
    assert_eq!(host.vendor.controls().len(), 2);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn it_does_not_wait_behind_a_message_the_actor_is_handing_over() {
    let (host, session, item) = waiting().await;
    host.vendor.steer_gate.hold();
    let message = ops::Message { session_id: session.clone(), text: "slow".to_owned(), attachments: Vec::new(), files: Vec::new() };
    let service = Arc::clone(&host.service);
    let steering = tokio::spawn(async move { service.steer_command("steer-2", message).await });
    host.vendor.steer_gate.entered.notified().await;
    press(&host, "press-1", &session, &item).await.unwrap();
    assert_eq!(host.vendor.controls(), ["send now turn-1 steer-1"]);
    host.vendor.steer_gate.release();
    steering.await.unwrap().unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vendor_that_does_not_offer_it_is_never_asked() {
    let (host, session, item) = waiting().await;
    host.vendor.hurry.offered.store(false, Ordering::SeqCst);
    let refused = told(press(&host, "press-1", &session, &item).await);
    assert_eq!(refused, (Code::VendorUnsupported, failure::SEND_NOW_NOT_OFFERED.to_owned()));
    assert!(host.vendor.controls().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_message_that_waits_is_asked_for_and_one_just_taken_is_no_error() {
    let (host, session, item) = waiting().await;
    let hello = messages(&host, &session).await.remove(0);
    // Of no item at all, and of no session.
    assert_eq!(told(press(&host, "press-1", &session, "no-such-item").await), not_waiting());
    let gone = press(&host, "press-2", "no-such-session", &item).await.unwrap_err();
    assert_eq!(gone.code, Code::VendorSessionNotFound);
    // A message that was sent, not steered, is one the vendor has.
    press(&host, "press-3", &session, &hello).await.unwrap();
    // Of another session: one at a time, as the fake's sessions share their output.
    host.service.close_command("close-1", &session).await.unwrap();
    let other = host.service.start_command("start-2", "claude", host.target()).await.unwrap().session_id;
    assert_eq!(told(press(&host, "press-4", &other, &item).await), not_waiting());
    assert!(host.vendor.controls().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_taken_or_dropped_meanwhile_is_not_asked_for() {
    let (host, session, item) = waiting().await;
    steer(&host, "steer-2", &session, "dropped").await;
    let dropped = messages(&host, &session).await.pop().unwrap();
    host.vendor.emit(taken("steer-1", Some("turn-1")));
    host.vendor.emit(taken("steer-2", None));
    read(&host, &session, &item).await;
    read(&host, &session, &dropped).await;
    press(&host, "press-1", &session, &item).await.unwrap();
    assert_eq!(told(press(&host, "press-2", &session, &dropped).await), not_waiting());
    assert!(host.vendor.controls().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_vault_a_closed_session_and_a_turn_that_is_over_ask_nothing() {
    let (host, session, item) = waiting().await;
    host.data.vault.lock();
    assert_eq!(press(&host, "press-1", &session, &item).await.unwrap_err().code, Code::VendorVaultLocked);
    assert!(host.vendor.controls().is_empty());
    host.stop().await;

    let (host, session, item) = waiting().await;
    host.vendor.emit(completed("turn-1"));
    host.until(&session, end_of("turn-1")).await;
    // The message still waits: the vendor takes it in a turn of its own.
    assert_eq!(press(&host, "press-1", &session, &item).await.unwrap_err().code, Code::VendorTurnNotActive);
    host.service.close_command("close-1", &session).await.unwrap();
    assert_eq!(press(&host, "press-2", &session, &item).await.unwrap_err().code, Code::VendorSessionNotFound);
    assert!(host.vendor.controls().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_wins_over_send_now() {
    let (host, session, item) = waiting().await;
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    let refused = press(&host, "press-1", &session, &item).await.unwrap_err();
    assert_eq!(refused.code, Code::Canceled);
    assert!(host.vendor.controls().is_empty());
    host.stop().await;

    // A stop while the request is out does not wait for it, and the turn reads as stopped.
    let (host, session, item) = waiting().await;
    host.vendor.control_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let pressing = tokio::spawn(async move { service.send_now_command("press-1", &id, &item).await });
    host.vendor.control_gate.entered.notified().await;
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    host.vendor.interrupted.notified().await;
    host.vendor.emit(ended("turn-1", "failed", "error_during_execution"));
    assert_eq!(host.until(&session, end_of("turn-1")).await.metadata.outcome, "interrupted");
    host.vendor.control_gate.release();
    // Still waiting for the writer when the Stop came: nothing was written, and the press says so.
    assert_eq!(pressing.await.unwrap().unwrap_err().code, Code::VendorTurnNotActive);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_of_the_vendor_is_told_in_words_and_a_turn_that_ended_is_none() {
    let (host, session, item) = waiting().await;
    *host.vendor.control_refused.lock().unwrap() = Some(|| Error::new(Code::FailedPrecondition, "claude refused it"));
    let refused = told(press(&host, "press-1", &session, &item).await);
    assert_eq!(refused, (Code::VendorSessionState, failure::SEND_NOW_REFUSED.to_owned()));
    *host.vendor.control_refused.lock().unwrap() = Some(turn_not_running);
    assert_eq!(told(press(&host, "press-2", &session, &item).await).0, Code::VendorTurnNotActive);
    // Nothing the vendor wrote comes through.
    host.vendor.control_fails.store(true, Ordering::SeqCst);
    let (_, words) = told(press(&host, "press-3", &session, &item).await);
    assert!(!words.contains(SECRET) && !host.log().contains(SECRET), "{words}");
    host.stop().await;
}

/// A press the vendor answers `stopped`, and the report that it took the message: into the turn that was running,
/// which the adapter does not end.
async fn taken_into_the_turn() -> (Host, String) {
    let (host, session, item) = waiting().await;
    *host.vendor.hurry.answer.lock().unwrap() = Some(SendNow::Stopped);
    press(&host, "press-1", &session, &item).await.unwrap();
    host.vendor.emit(taken("steer-1", Some("turn-1")));
    read(&host, &session, &item).await;
    let stored = host.transcripts.records().stored_item(&session, &item).await.unwrap();
    assert_eq!((stored.turn_id.as_str(), stored.metadata.status.as_str()), ("turn-1", ""));
    assert_eq!(host.state(&session).await, "running");
    (host, session)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_turn_goes_on_after_the_press_and_is_steered_and_stopped_as_any_other() {
    let (host, session) = taken_into_the_turn().await;
    steer(&host, "steer-2", &session, "and this").await;
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    host.vendor.interrupted.notified().await;
    host.vendor.emit(ended("turn-1", "failed", "error_during_execution"));
    assert_eq!(host.until(&session, end_of("turn-1")).await.metadata.outcome, "interrupted");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_lock_stops_the_reply_to_the_message() {
    let (host, _) = taken_into_the_turn().await;
    host.data.vault.lock();
    host.vendor.interrupted.notified().await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_that_exits_before_it_takes_the_message_ends_the_turn() {
    let (host, session, item) = waiting().await;
    *host.vendor.hurry.answer.lock().unwrap() = Some(SendNow::Stopped);
    press(&host, "press-1", &session, &item).await.unwrap();
    host.vendor.crash();
    host.until(&session, |event| event.kind == "VendorSessionClosed").await;
    host.until(&session, end_of("turn-1")).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_composer_offers_it_only_while_a_turn_runs_and_is_read_again_when_the_vendor_says_so() {
    let host = Host::start().await;
    let session = host.session().await;
    let words = || async {
        let state = host.service.composer_state(&Check::default(), &session, None).await.unwrap();
        let facts = state.session.into_option().unwrap();
        (facts.send_now_label, facts.send_now_tooltip)
    };
    let none = (String::new(), String::new());
    host.send("send-1", &session, "hello").await.unwrap();
    assert_eq!(words().await, none);
    let stored = host.transcripts.records().snapshot(&session).await.unwrap();
    let before = stored.last_sequence;
    host.vendor.hurry.offered.store(true, Ordering::SeqCst);
    host.vendor.emit(Observation { init: Some(Init { send_now: true, ..Init::default() }), ..Observation::default() });
    // The change of state is what wakes the clients.
    host.until(&session, |event| event.sequence > before && event.kind == "VendorSessionStateChanged").await;
    // To tell the readers of it is no activity.
    assert_eq!(host.transcripts.records().snapshot(&session).await.unwrap().updated_at, stored.updated_at);
    let tip = "Claude stops what it is doing and takes your waiting messages now. A running command may be cut off.";
    assert_eq!(words().await, ("Send now".to_owned(), tip.to_owned()));
    host.vendor.emit(completed("turn-1"));
    host.until(&session, end_of("turn-1")).await;
    assert_eq!(words().await, none);
    host.stop().await;
}

/// Pressed while the vendor's writer is busy: a Stop or a vault lock that comes first writes nothing, and the
/// press does not report success.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_that_comes_while_the_request_waits_for_the_writer_wins() {
    let (host, session, item) = waiting().await;
    host.vendor.control_gate.hold();
    let service = Arc::clone(&host.service);
    let (at, said) = (session.clone(), item.clone());
    let pressed = tokio::spawn(async move { service.send_now_command("press-1", &at, &said).await });
    host.vendor.control_gate.entered.notified().await;
    host.service.interrupt_command("stop-1", &session).await.unwrap();
    host.vendor.control_gate.release();
    assert_eq!(pressed.await.unwrap().unwrap_err().code, Code::VendorTurnNotActive);
    host.stop().await;
}

/// Stored as not delivered, and not yet dropped from the waiting list: a press is told so, not passed on.
#[tokio::test(flavor = "multi_thread")]
async fn a_press_reads_the_stored_message_before_it_asks() {
    let (host, session, item) = waiting().await;
    host.vendor.emit(taken("steer-1", None));
    read(&host, &session, &item).await;
    // The actor takes this after the report: its list is as new as it gets, and the old token is put back.
    steer(&host, "steer-2", &session, "and this").await;
    host.service.live(&session).unwrap().hurry.note(&[("steer-1".to_owned(), item.clone())]);
    assert_eq!(told(press(&host, "press-1", &session, &item).await), not_waiting());
    assert!(host.vendor.controls().is_empty());
    host.stop().await;
}

/// As a Stop: a lock that comes while the request waits for the writer writes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_vault_lock_that_comes_while_the_request_waits_for_the_writer_wins() {
    let (host, session, item) = waiting().await;
    host.vendor.control_gate.hold();
    let service = Arc::clone(&host.service);
    let (at, said) = (session.clone(), item.clone());
    let pressed = tokio::spawn(async move { service.send_now_command("press-1", &at, &said).await });
    host.vendor.control_gate.entered.notified().await;
    host.data.vault.lock();
    host.vendor.control_gate.release();
    assert_eq!(pressed.await.unwrap().unwrap_err().code, Code::VendorTurnNotActive);
    host.stop().await;
}

/// The order of the CLI: both messages are dropped before the result of the turn the person stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_turn_with_two_waiting_messages_reads_interrupted_and_neither_is_delivered() {
    let (host, session, first) = waiting().await;
    steer(&host, "steer-2", &session, "and this").await;
    let second = messages(&host, &session).await.pop().unwrap();
    host.service.interrupt_command("stop-1", &session).await.unwrap();
    host.vendor.emit(taken("steer-1", None));
    host.vendor.emit(taken("steer-2", None));
    host.vendor.emit(ended("turn-1", "failed", "error_during_execution"));
    assert_eq!(host.until(&session, end_of("turn-1")).await.metadata.outcome, "interrupted");
    for item in [first, second] {
        let stored = host.transcripts.records().stored_item(&session, &item).await.unwrap();
        assert_eq!((stored.turn_id.as_str(), stored.metadata.status.as_str()), ("turn-1", MESSAGE_NOT_DELIVERED));
    }
    host.stop().await;
}

/// The turn that goes on after the aborted result is still the running one: nothing is compacted into it.
#[tokio::test(flavor = "multi_thread")]
async fn compact_waits_until_the_turn_that_goes_on_has_ended() {
    let host = Host::start().await;
    *host.vendor.commands.lock().unwrap() = vec![SlashCommand { name: "compact".to_owned(), description: String::new() }];
    host.vendor.hurry.offered.store(true, Ordering::SeqCst);
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    steer(&host, "steer-1", &session, "more").await;
    let item = messages(&host, &session).await.pop().unwrap();
    *host.vendor.hurry.answer.lock().unwrap() = Some(SendNow::Stopped);
    press(&host, "press-1", &session, &item).await.unwrap();
    host.vendor.emit(taken("steer-1", Some("turn-1")));
    read(&host, &session, &item).await;
    let state = host.service.composer_state(&Check::default(), &session, None).await.unwrap();
    assert_eq!(state.compaction.as_option().map(|c| c.disabled_reason.as_str()), Some("Wait for the turn to finish."));
    let message = ops::Message { session_id: session.clone(), text: "/compact".to_owned(), attachments: Vec::new(), files: Vec::new() };
    assert_eq!(host.service.compact_command("c-1", message).await.unwrap_err().code, Code::VendorSessionState);
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}
