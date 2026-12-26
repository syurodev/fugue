//! The session controls while a request of the vendor waits: a cancel of the queued messages
//! ends it as a stop does; a mode change and a steer leave it to the user.

use fugue_platform::errcode::Code;

use super::approvals::{permission, reply};
use super::*;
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
    let message = ops::Message { session_id: session.clone(), text: "more".to_owned(), attachments: Vec::new() };
    host.service.steer_command("steer-1", message).await.unwrap();
    assert_eq!(host.vendor.steered(), ["turn-1:more"]);
    assert_eq!(host.approvals().pending()[0].request_id, ticket.request_id);
    assert!(host.vendor.decisions.lock().unwrap().is_empty());
    // The answer is still about the call that was shown.
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    assert_eq!(host.answered(1).await, [("ask-1".to_owned(), true, false)]);
    host.stop().await;
}
