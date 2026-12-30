//! The session controls while a request of the vendor waits: a cancel of the queued messages
//! ends it as a stop does; a mode change and a steer leave it to the user. A grant for the session is in line with the mode
//! changes.

use std::time::Duration;

use fugue_platform::errcode::Code;

use fugue_vendor_contract::ServerRequestKind;

use super::approvals::{permission, reply, request};
use super::*;
use crate::services::interaction::Reply;
use crate::services::vendor::AnswerGate;

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_of_queued_messages_ends_what_waits_and_shows_nothing_new_of_the_turn() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.service.cancel_queued_command("cancel-1", &session).await.unwrap();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    assert_eq!(host.vendor.controls(), ["cancel queued turn-1"]);
    assert!(host.approvals().pending().is_empty());
    let late = host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap_err();
    assert_eq!(late.code(), Code::InteractionNotFound);
    let live = host.service.live(&session).unwrap();
    assert!(!AnswerGate::open(live.as_ref(), "turn-1"));
    // A request of that turn that was on its way is refused, not shown.
    host.emit_request(permission("ask-2", "turn-1"));
    assert_eq!(host.answered(2).await[1], Host::refused("ask-2"));
    assert!(host.approvals().pending().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_whose_cancel_the_vendor_refused_can_ask_again() {
    let (host, session) = Host::working().await;
    host.ask(permission("ask-1", "turn-1")).await;
    host.vendor.cancel_refused.store(true, Ordering::SeqCst);
    host.service.cancel_queued_command("cancel-1", &session).await.unwrap_err();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    let again = host.ask(permission("ask-2", "turn-1")).await;
    host.approvals().answer(reply(&again, "answer-1", "answered", "allow")).await.unwrap();
    assert_eq!(host.answered(2).await[1], ("ask-2".to_owned(), true, false));
    host.stop().await;
}

/// The answer was taken and is being recorded when the user cancels the queued messages.
#[tokio::test(flavor = "multi_thread")]
async fn an_allow_taken_before_a_cancel_of_queued_messages_never_reaches_the_vendor() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.allow_held_back(&ticket).await;
    host.service.cancel_queued_command("cancel-1", &session).await.unwrap();
    host.snapshots.gate.release();
    let answers = host.answered(2).await;
    assert!(answers.contains(&Host::refused("ask-1")), "{answers:?}");
    assert!(answers.iter().all(|(_, allow, _)| !allow), "{answers:?}");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mode_change_and_a_steer_leave_an_open_request_to_the_user() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    let view = host.service.set_mode_command("mode-1", &session, "plan").await.unwrap();
    assert_eq!(view.permission_mode, "plan");
    let message = ops::Message { session_id: session.clone(), text: "more".to_owned(), attachments: Vec::new(), files: Vec::new() };
    host.service.steer_command("steer-1", message).await.unwrap();
    assert_eq!(host.vendor.steered(), ["turn-1:more"]);
    assert_eq!(host.approvals().pending()[0].request_id, ticket.request_id);
    assert!(host.vendor.decisions.lock().unwrap().is_empty());
    // The answer is still about the call that was shown.
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    assert_eq!(host.answered(1).await, [("ask-1".to_owned(), true, false)]);
    host.stop().await;
}

/// The mode the journal records for the session.
async fn recorded_mode(host: &Host, session: &str) -> String {
    host.transcripts.records().snapshot(session).await.unwrap().permission_mode
}

/// Lets what waits for the actor or the store get as far as it can.
async fn settle(host: &Host, session: &str) {
    for _ in 0..4 {
        host.state(session).await;
        run_others().await;
    }
}

// One thread: the steps below rely on it.
#[tokio::test]
async fn a_grant_for_the_session_waits_for_the_mode_change_before_it() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.vendor.control_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let switch = tokio::spawn(async move { service.set_mode_command("plan", &id, "plan").await });
    host.vendor.control_gate.entered.notified().await;
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow_session")).await.unwrap();
    settle(&host, &session).await;
    assert!(host.vendor.decisions.lock().unwrap().is_empty(), "the grant overtook the mode change");
    host.vendor.control_gate.release();
    switch.await.unwrap().unwrap();
    assert_eq!(host.answered(1).await, [("ask-1".to_owned(), true, false)]);
    host.stop().await;
}

/// The last choice of the user wins: the grant was given first, so the mode asked for after it
/// is the one the CLI ends in.
// One thread: the steps below rely on it.
#[tokio::test]
async fn a_mode_asked_for_after_a_session_grant_follows_it_while_the_answer_is_recorded() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.answer_held_back(&ticket, "allow_session").await;
    run_others().await;
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let switch = tokio::spawn(async move { service.set_mode_command("plan", &id, "plan").await });
    run_others().await;
    host.vendor.control_gate.hold();
    host.snapshots.gate.release();
    let sent = tokio::time::timeout(Duration::from_secs(30), host.vendor.control_gate.entered.notified()).await;
    assert!(sent.is_ok(), "the mode change was never sent; log={}", host.log());
    assert_eq!(host.vendor.decisions.lock().unwrap().len(), 1, "the mode change overtook the grant");
    host.vendor.control_gate.release();
    assert_eq!(switch.await.unwrap().unwrap().permission_mode, "plan");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mode_a_session_grant_set_is_recorded_and_the_journal_says_what_was_granted() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    // What the CLI has once it was told of the grant.
    "acceptEdits".clone_into(&mut host.vendor.mode.lock().unwrap());
    assert_eq!(recorded_mode(&host, &session).await, "");
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow_session")).await.unwrap();
    host.answered(1).await;
    for _ in 0..1000 {
        if recorded_mode(&host, &session).await == "acceptEdits" {
            break;
        }
        settle(&host, &session).await;
    }
    assert_eq!(recorded_mode(&host, &session).await, "acceptEdits");
    let recorded = host.decisions_recorded(&session).await;
    // The fake vendor words its options with their ids.
    assert!(host.sealed(&session, &recorded[0]).await.contains(r#""grant":"allow_session""#));
    host.stop().await;
}

/// The vendor's adapter gives a tool that needs the person, and has no questions to show, as a
/// confirmation: no typed text allows it, and a question with nothing to show is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_typed_no_never_allows_and_a_question_with_nothing_to_show_is_refused() {
    let (host, _session) = Host::working().await;
    host.emit_request(request("ask-1", "turn-1", ServerRequestKind::Question, "ExitPlanMode"));
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    assert!(host.approvals().pending().is_empty());
    let ticket = host.ask(permission("ask-2", "turn-1")).await;
    let no = Reply { text: "No, do not do this".to_owned(), ..reply(&ticket, "answer-1", "answered", "") };
    assert!(host.approvals().answer(no).await.is_err());
    let denied = Reply { text: "No, do not do this".to_owned(), ..reply(&ticket, "answer-2", "denied", "") };
    host.approvals().answer(denied).await.unwrap();
    assert_eq!(host.answered(2).await[1], ("ask-2".to_owned(), false, false));
    host.stop().await;
}
