//! The last step of an answer: what comes while it waits to be written holds it back, a vendor id
//! never stands for two requests, and an answer that cannot be written does not leave the vendor
//! waiting.

use std::sync::atomic::Ordering;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{session_closed, turn_not_running};

use super::approvals::{permission, reply};
use super::*;
use crate::services::vendor::{AnswerGate, Asking};

/// An answered request whose line waits for the vendor's input.
async fn held_at_the_write() -> (Host, String) {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.vendor.answer_gate.hold();
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    host.vendor.answer_gate.entered.notified().await;
    (host, session)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_that_comes_while_the_answer_waits_for_the_write_holds_it_back() {
    let (host, session) = held_at_the_write().await;
    host.service.interrupt_command("stop-1", &session).await.unwrap();
    host.vendor.answer_gate.release();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_locked_and_unlocked_after_the_answer_was_taken_holds_it_back() {
    let (host, _session) = held_at_the_write().await;
    host.data.vault.lock();
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.vendor.answer_gate.release();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_locked_after_the_answer_was_taken_holds_it_back() {
    let (host, _session) = held_at_the_write().await;
    host.data.vault.lock();
    host.vendor.answer_gate.release();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_vendor_id_open_in_two_turns_allows_neither() {
    let (host, session) = Host::working().await;
    let first = host.ask(permission("ask-1", "turn-1")).await;
    let live = host.service.live(&session).unwrap();
    host.approvals().relay().relay(Asking {
        session_id: session.clone(),
        workspace_id: host.data.workspace.clone(),
        turn_id: "turn-2".to_owned(),
        request: permission("ask-1", "turn-2"),
        session: Arc::clone(&live.session),
        gate: Arc::clone(&live) as Arc<dyn AnswerGate>,
    });
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    assert!(host.approvals().pending().is_empty());
    let late = host.approvals().answer(reply(&first, "answer-1", "answered", "allow")).await.unwrap_err();
    assert_eq!(late.code(), Code::InteractionNotFound);
    assert_eq!(host.vendor.decisions.lock().unwrap().len(), 1);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_cannot_be_written_to_a_running_session_closes_it() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    *host.vendor.resolve_fails.lock().unwrap() = Some(turn_not_running);
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    for _ in 0..1000 {
        if host.vendor.closes.load(Ordering::SeqCst) == 1 {
            break;
        }
        host.state(&session).await;
        run_others().await;
    }
    assert_eq!(host.vendor.closes.load(Ordering::SeqCst), 1, "log={}", host.log());
    assert!(host.log().contains("was not written"));
    host.stop().await;
}

/// The session ended while the answer was on its way: what closes it is what ended it, not a
/// failure of this host. One thread: once the fake was asked, the relay has acted on its error
/// before this runs again.
#[tokio::test]
async fn an_answer_that_finds_its_session_ended_leaves_the_close_to_the_session() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    let live = host.service.live(&session).unwrap();
    *host.vendor.resolve_fails.lock().unwrap() = Some(session_closed);
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    let asked = tokio::time::timeout(Duration::from_secs(30), host.vendor.resolved.notified()).await;
    assert!(asked.is_ok(), "the answer was never written; log={}", host.log());
    assert_eq!(live.close_requested(), None, "log={}", host.log());
    host.stop().await;
}
