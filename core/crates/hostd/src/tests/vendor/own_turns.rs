//! A turn the vendor begins by itself (FUG-695): open from its first word, stopped by Stop and by a vault lock, and
//! said to run while the state stays `ready`.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{Observation, TurnEnd};

use super::composer::Check;
use super::*;

const OWN: &str = "vendor-0197a3b0-0000-7000-8000-000000000001";

/// A ready session in which the vendor has begun a turn of its own and written nothing yet.
async fn in_an_own_turn() -> (Host, String) {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(completed("turn-1"));
    let first = host.until(&session, of("VendorTurnEnded")).await;
    begins(&host);
    host.until(&session, |event| event.sequence > first.sequence && event.kind == "VendorTurnStarted").await;
    (host, session)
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
        let message = ops::Message { session_id: id, text: "and this".to_owned(), attachments: Vec::new() };
        service.send_command("send-2", message).await
    });
    host.vendor.send_gate.entered.notified().await;
    assert_eq!(host.state(&session).await, "ready");
    assert!(says_own_turn(&host, &session).await);
    host.vendor.send_gate.release();
    sending.await.unwrap().unwrap();
    host.stop().await;
}
