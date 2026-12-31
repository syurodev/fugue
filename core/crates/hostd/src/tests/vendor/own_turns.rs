//! A turn the vendor begins by itself (FUG-695): open from its first word, stopped by Stop and by a vault lock, and
//! said to run while the state stays `ready`.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_transcript::MESSAGE_NOT_DELIVERED;
use fugue_vendor_contract::{Observation, TurnEnd};

use super::approvals::permission;
use super::composer::Check;
use super::subagent_asks::asked;
use super::*;

const OWN: &str = "vendor-0197a3b0-0000-7000-8000-000000000001";

/// A ready session in which the vendor has begun a turn of its own and written nothing yet.
async fn in_an_own_turn() -> (Host, String) {
    own_turn_of(Host::start().await).await
}

/// A ready session whose first turn is over.
async fn between_turns(host: &Host) -> (String, i64) {
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(completed("turn-1"));
    let first = host.until(&session, of("VendorTurnEnded")).await;
    (session, first.sequence)
}

async fn own_turn_of(host: Host) -> (Host, String) {
    let (session, first) = between_turns(&host).await;
    begins(&host);
    host.until(&session, |event| event.sequence > first && event.kind == "VendorTurnStarted").await;
    opened(&host).await;
    (host, session)
}

/// The actor is done with the start of the own turn, its snapshot included: the next thing held is another.
async fn opened(host: &Host) {
    let done = async {
        while !host.snapshots.calls().iter().any(|call| call.starts_with("track") && call.contains(OWN)) {
            tokio::task::yield_now().await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(10), done).await.is_ok(), "no own turn; log={}", host.log());
}

/// The vendor was asked to stop; a test fails instead of waiting for ever.
async fn asked_to_stop(host: &Host) {
    let asked = tokio::time::timeout(Duration::from_secs(10), host.vendor.interrupted.notified());
    assert!(asked.await.is_ok(), "the vendor was not asked to stop; log={}", host.log());
}

/// Sends a message and holds it while it is prepared, before the vendor sees it.
async fn held_in_preparation(host: &Host, session: &str) -> tokio::task::JoinHandle<Result<(), Code>> {
    host.snapshots.gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.to_owned());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "and this".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-2", message).await.map_err(|err| err.code)
    });
    host.snapshots.gate.entered.notified().await;
    sending
}

fn begins(host: &Host) {
    *host.vendor.own.lock().unwrap() = Some(OWN.to_owned());
    host.vendor.emit(Observation { own_turn: Some(OWN.to_owned()), ..Default::default() });
}

fn over(host: &Host, turn: &str) {
    *host.vendor.own.lock().unwrap() = None;
    interrupted(host, turn);
}

fn interrupted(host: &Host, turn: &str) {
    let end = TurnEnd { turn_id: turn.to_owned(), outcome: "interrupted".to_owned(), ..Default::default() };
    host.vendor.emit(Observation { turn_end: Some(end), ..Default::default() });
}

async fn says_own_turn(host: &Host, session: &str) -> bool {
    let state = host.service.composer_state(&Check::default(), session, None).await.unwrap();
    state.session.own_turn
}

async fn ended(host: &Host, session: &str, turn: &str) -> String {
    let found = host.until(session, |event| event.kind == "VendorTurnEnded" && event.metadata.turn_id == turn).await;
    found.metadata.outcome
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_reaches_the_turn_the_vendor_began_by_itself() {
    let (host, session) = in_an_own_turn().await;
    assert_eq!(host.state(&session).await, "ready");
    assert!(says_own_turn(&host, &session).await);
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    host.vendor.interrupted.notified().await;
    over(&host, OWN);
    assert_eq!(ended(&host, &session, OWN).await, "interrupted");
    assert!(!says_own_turn(&host, &session).await);
    // Nothing is left to stop.
    let refused = host.service.interrupt_command("stop-2", &session).await.unwrap_err();
    assert_eq!(refused.code, Code::VendorTurnNotActive);
    assert_eq!(host.vendor.interrupts.load(Ordering::SeqCst), 1);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_lock_stops_an_own_turn_and_the_session_waits() {
    let (host, session) = in_an_own_turn().await;
    host.data.vault.lock();
    host.vendor.interrupted.notified().await;
    host.until(&session, |event| event.metadata.state == "waiting").await;
    over(&host, OWN);
    assert_eq!(ended(&host, &session, OWN).await, "interrupted");
    assert_eq!(host.vendor.interrupts.load(Ordering::SeqCst), 1);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_during_an_own_turn_is_the_one_a_stop_stops_and_both_end() {
    let (host, session) = in_an_own_turn().await;
    host.send("send-2", &session, "and this").await.unwrap();
    host.until(&session, |event| event.kind == "VendorTurnStarted" && event.metadata.turn_id == "turn-2").await;
    while host.state(&session).await != "running" {
        tokio::task::yield_now().await;
    }
    assert!(!says_own_turn(&host, &session).await, "the state says that a turn runs");
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    host.vendor.interrupted.notified().await;
    // The vendor took the message into its own turn, so that one has no result of its own.
    *host.vendor.own.lock().unwrap() = None;
    interrupted(&host, "turn-2");
    assert_eq!(ended(&host, &session, "turn-2").await, "interrupted");
    assert_eq!(ended(&host, &session, OWN).await, "interrupted");
    assert!(!says_own_turn(&host, &session).await);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_own_turn_the_vendor_still_runs_stays_when_the_message_behind_it_is_cancelled() {
    let (host, session) = in_an_own_turn().await;
    host.send("send-2", &session, "and this").await.unwrap();
    interrupted(&host, "turn-2");
    assert_eq!(ended(&host, &session, "turn-2").await, "interrupted");
    assert!(says_own_turn(&host, &session).await);
    // Its own result closes it, not the end of the message's turn. The vendor still says it runs until the
    // result is in: that end of the message's turn may still be in work.
    host.vendor.emit(completed(OWN));
    assert_eq!(ended(&host, &session, OWN).await, "completed");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_own_turn_is_still_said_to_run_while_a_message_is_on_its_way() {
    let (host, session) = in_an_own_turn().await;
    host.vendor.send_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "and this".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-2", message).await
    });
    host.vendor.send_gate.entered.notified().await;
    assert_eq!(host.state(&session).await, "ready");
    assert!(says_own_turn(&host, &session).await);
    host.vendor.send_gate.release();
    sending.await.unwrap().unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_a_message_is_prepared_stops_the_own_turn_too() {
    // No message before it: the fake keeps naming the turn of one as running after its end.
    let host = Host::start().await;
    let session = host.session().await;
    begins(&host);
    opened(&host).await;
    let sending = held_in_preparation(&host, &session).await;
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    asked_to_stop(&host).await;
    host.snapshots.gate.release();
    assert_eq!(sending.await.unwrap(), Err(Code::Canceled));
    assert!(host.vendor.sent().is_empty());
    over(&host, OWN);
    assert_eq!(ended(&host, &session, OWN).await, "interrupted");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_reaches_the_own_turn_while_a_message_is_prepared() {
    let (host, session) = in_an_own_turn().await;
    let sending = held_in_preparation(&host, &session).await;
    host.data.vault.lock();
    asked_to_stop(&host).await;
    host.snapshots.gate.release();
    assert!(sending.await.unwrap().is_err());
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_own_turn_that_begins_under_a_locked_vault_is_stopped_before_its_snapshot() {
    let host = Host::start().await;
    let (session, _) = between_turns(&host).await;
    host.data.vault.lock();
    host.until(&session, |event| event.metadata.state == "waiting").await;
    host.snapshots.gate.hold();
    begins(&host);
    asked_to_stop(&host).await;
    host.snapshots.gate.release();
    over(&host, OWN);
    assert_eq!(ended(&host, &session, OWN).await, "interrupted");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_during_an_approval_of_an_own_turn_stops_it_and_ends_the_question() {
    let (host, session) = own_turn_of(Host::asking().await).await;
    host.ask(permission("ask-1", OWN)).await;
    host.data.vault.lock();
    asked_to_stop(&host).await;
    assert_eq!(host.answered(1).await.len(), 1);
    assert!(!host.answered(1).await[0].1, "nothing is allowed under a lock");
    assert!(host.approvals().pending().is_empty());
    over(&host, OWN);
    assert_eq!(ended(&host, &session, OWN).await, "interrupted");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_that_asks_after_the_stop_of_an_own_turn_is_refused() {
    let (host, session) = own_turn_of(Host::asking().await).await;
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    asked_to_stop(&host).await;
    host.emit_request(asked("ask-1"));
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    over(&host, OWN);
    assert_eq!(ended(&host, &session, OWN).await, "interrupted");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_the_vendor_dropped_is_marked_undelivered() {
    let (host, session) = in_an_own_turn().await;
    host.send("send-2", &session, "and this").await.unwrap();
    let end = TurnEnd { turn_id: "turn-2".to_owned(), outcome: "interrupted".to_owned(), undelivered: true, ..Default::default() };
    host.vendor.emit(Observation { turn_end: Some(end), ..Default::default() });
    assert_eq!(ended(&host, &session, "turn-2").await, "interrupted");
    let items = host.transcripts.records().transcript(&session, 0, 100).await.unwrap();
    let messages: Vec<&str> = items.iter().filter(|item| item.kind == "user_message").map(|item| item.metadata.status.as_str()).collect();
    assert_eq!(messages, ["", MESSAGE_NOT_DELIVERED]);
    host.stop().await;
}

/// As the adapter answers while a message is being written to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_the_vendor_could_not_take_leaves_the_own_turn_answerable() {
    let (host, session) = own_turn_of(Host::asking().await).await;
    *host.vendor.own.lock().unwrap() = None;
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    let cleared = async {
        while host.service.live(&session).unwrap().gate().own_stopped.is_some() {
            tokio::task::yield_now().await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(10), cleared).await.is_ok(), "still marked; log={}", host.log());
    host.ask(permission("ask-1", OWN)).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_own_turn_that_does_not_stop_ends_unknown_and_the_session_says_so() {
    let (host, session) = in_an_own_turn().await;
    host.vendor.interrupt_fails.store(true, Ordering::SeqCst);
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    assert_eq!(ended(&host, &session, OWN).await, "unknown");
    assert_eq!(host.state(&session).await, "detached");
    assert!(!says_own_turn(&host, &session).await);
    host.stop().await;
}

/// The end snapshot keeps what the files held at the start of the turn, and a reader asks for that as soon as the
/// turn is said to be over.
#[tokio::test(flavor = "multi_thread")]
async fn an_own_turn_is_said_to_run_until_its_end_snapshot_is_taken() {
    let (host, session) = in_an_own_turn().await;
    host.snapshots.end_gate.hold();
    over(&host, OWN);
    host.snapshots.end_gate.entered.notified().await;
    assert!(says_own_turn(&host, &session).await);
    host.snapshots.end_gate.release();
    ended(&host, &session, OWN).await;
    assert!(!says_own_turn(&host, &session).await);
    host.stop().await;
}
