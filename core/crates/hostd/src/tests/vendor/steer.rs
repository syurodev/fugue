//! A message into the running turn: once per command id, only into the turn the user saw, never
//! after a stop or a lock, and never sent again when the vendor may have it. No prompt is queued.

use std::sync::atomic::Ordering;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::{session_closed, turn_not_running, Attachment, CloseReason};

use super::live::{Command, Seen};
use super::once::hold_store;
use super::*;
use futures::FutureExt;

/// A session with `turn-1` running.
async fn running() -> (Host, String) {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    (host, session)
}

fn text(session: &str, said: &str) -> ops::Message {
    ops::Message { session_id: session.to_owned(), text: said.to_owned(), attachments: Vec::new(), files: Vec::new() }
}

async fn steer(host: &Host, command: &str, session: &str, said: &str) -> Result<(), failure::Failed> {
    host.service.steer_command(command, text(session, said)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_goes_into_the_running_turn_once_also_after_a_restart() {
    let (host, session) = running().await;
    steer(&host, "steer-1", &session, "more").await.unwrap();
    steer(&host, "steer-1", &session, "more").await.unwrap();
    assert_eq!(host.vendor.steered(), ["turn-1:more"]);
    let (host, _dead) = host.crashed().await;
    steer(&host, "steer-1", &session, "more").await.unwrap();
    assert!(host.vendor.steered().is_empty());
    let other = steer(&host, "steer-1", &session, "something else").await.unwrap_err();
    let as_send = host.send("steer-1", &session, "more").await.unwrap_err();
    assert_eq!((other.code, as_send.code), (Code::VendorCommandConflict, Code::VendorCommandConflict));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_steer_reaches_the_vendor_without_a_turn_after_a_stop_or_with_a_locked_vault() {
    let host = Host::start().await;
    let session = host.session().await;
    assert_eq!(steer(&host, "steer-1", &session, "early").await.unwrap_err().code, Code::VendorTurnNotActive);
    host.send("send-1", &session, "hello").await.unwrap();
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    // The turn is still recorded as running until the vendor says it ended.
    assert_eq!(steer(&host, "steer-2", &session, "after the stop").await.unwrap_err().code, Code::Canceled);
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    host.send("send-2", &session, "again").await.unwrap();
    host.data.vault.lock();
    assert_eq!(steer(&host, "steer-3", &session, "locked").await.unwrap_err().code, Code::VendorVaultLocked);
    assert!(host.vendor.steered().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_steer_reaches_a_closed_session() {
    let (host, session) = running().await;
    host.service.close_command("close-1", &session).await.unwrap();
    assert_eq!(steer(&host, "steer-1", &session, "too late").await.unwrap_err().code, Code::VendorSessionState);
    assert!(host.vendor.steered().is_empty());
    host.stop().await;
}

// One thread: the second steer must be queued before the vault is locked.
#[tokio::test]
async fn a_steer_waiting_for_the_actor_asks_the_vault_again() {
    let (host, session) = running().await;
    host.vendor.steer_gate.hold();
    let waiting = |command: &'static str, said: &'static str| {
        let (service, message) = (Arc::clone(&host.service), text(&session, said));
        tokio::spawn(async move { service.steer_command(command, message).await })
    };
    let first = waiting("steer-1", "first");
    host.vendor.steer_gate.entered.notified().await;
    let second = waiting("steer-2", "second");
    for _ in 0..4 {
        host.state(&session).await;
        run_others().await;
    }
    host.data.vault.lock();
    host.vendor.steer_gate.release();
    let _ = first.await.unwrap();
    assert_eq!(second.await.unwrap().unwrap_err().code, Code::VendorVaultLocked);
    assert_eq!(host.vendor.steered(), ["turn-1:first"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_never_lands_in_a_turn_the_user_did_not_see() {
    let (host, session) = running().await;
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    host.send("send-2", &session, "next").await.unwrap();
    let live = host.service.live(&session).unwrap();
    let earlier = live.gate().sends - 1;
    // What a call taken while `turn-1` ran, or before any turn, hands the actor now.
    // The last is what a steer saw while the first send was starting, and then spent scaling.
    for (at, seen) in [Seen::Turn("turn-1".to_owned()), Seen::Nothing, Seen::Starting(earlier)].into_iter().enumerate() {
        let claim = deliver::Claim::new(&format!("late-{at}"), [0; 32]);
        let input = fugue_vendor_contract::Input { text: "late".to_owned(), ..Default::default() };
        let sent = super::sent::Sent::new("late".to_owned(), Vec::new(), Vec::new());
        let answer = live.call(|reply| Command::Steer { input, sent, claim, seen, reply }).await.unwrap();
        assert_eq!(answer.unwrap_err().code, Code::VendorTurnNotActive);
    }
    assert!(host.vendor.steered().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_the_vendor_did_not_take_can_be_sent_again_and_one_in_doubt_cannot() {
    let (host, session) = running().await;
    // The two refusals that say nothing was written, and one that says nothing of that.
    *host.vendor.steer_refused.lock().unwrap() = Some(turn_not_running);
    assert_eq!(steer(&host, "steer-1", &session, "more").await.unwrap_err().code, Code::VendorTurnNotActive);
    *host.vendor.steer_refused.lock().unwrap() = Some(session_closed);
    assert_eq!(steer(&host, "steer-3", &session, "more").await.unwrap_err().code, Code::VendorSessionState);
    *host.vendor.steer_refused.lock().unwrap() = Some(|| Error::new(Code::Internal, "the vendor pipe broke"));
    assert_eq!(steer(&host, "steer-2", &session, "more").await.unwrap_err().code, Code::Internal);
    let (host, _dead) = host.crashed().await;
    // Free: only the stopped session refuses them now.
    for free in ["steer-1", "steer-3"] {
        assert_eq!(steer(&host, free, &session, "more").await.unwrap_err().code, Code::VendorSessionState);
    }
    assert_eq!(steer(&host, "steer-2", &session, "more").await.unwrap_err().code, Code::VendorDeliveryUnknown);
    assert!(host.vendor.steered().is_empty());
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_steer_the_vendor_never_answers_ends_the_session_as_unknown() {
    let (host, session) = running().await;
    let frozen = freeze_time();
    host.vendor.steer_gate.hold();
    let (service, message) = (Arc::clone(&host.service), text(&session, "more"));
    let steering = tokio::spawn(async move { service.steer_command("steer-1", message).await });
    host.vendor.steer_gate.entered.notified().await;
    tokio::time::advance(command::ANSWER_LIMIT + Duration::from_millis(2)).await;
    assert_eq!(steering.await.unwrap().unwrap_err().code, Code::DeadlineExceeded);
    tokio::time::advance(deliver::DELIVERY_LIMIT).await;
    drop(frozen);
    tokio::time::resume();
    host.until(&session, |event| event.metadata.state == "detached" || event.kind == "VendorSessionClosed").await;
    assert_eq!(steer(&host, "steer-1", &session, "more").await.unwrap_err().code, Code::VendorDeliveryUnknown);
    assert_eq!(host.vendor.steered(), ["turn-1:more"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_whose_vendor_steers_holds_no_prompt() {
    let (host, session) = running().await;
    assert_eq!(host.service.queue_command(text(&session, "later")).await.unwrap_err().code, Code::VendorUnsupported);
    assert_eq!(host.service.queue_command(text("none", "later")).await.unwrap_err().code, Code::VendorSessionNotFound);
    let all = host.service.cancel_queued_prompts("cancel-1", &session, "").await.unwrap();
    let one = host.service.cancel_queued_prompts("cancel-2", &session, "p1").await.unwrap();
    assert_eq!((all, one), ((0, "No messages were queued."), (0, "That message was already sent.")));
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}

/// The answer of a steer handed to the actor itself, past the checks made before it.
fn handed(host: &Host, session: &str) -> tokio::task::JoinHandle<Result<(), failure::Failed>> {
    let live = host.service.live(session).unwrap();
    tokio::spawn(async move {
        let claim = deliver::Claim::new("direct-1", [7; 32]);
        let input = fugue_vendor_contract::Input { text: "more".to_owned(), ..Default::default() };
        let sent = super::sent::Sent::new("more".to_owned(), Vec::new(), Vec::new());
        live.call(|reply| Command::Steer { input, sent, claim, seen: Seen::Turn("turn-1".to_owned()), reply }).await.unwrap()
    })
}

// One thread: the steps below rely on it.
#[tokio::test]
async fn a_vault_locked_after_the_claim_keeps_a_steer_from_the_vendor() {
    let (host, session) = running().await;
    let (release, _holder) = hold_store(&host).await;
    let steering = handed(&host, &session);
    run_others().await;
    let (claimed, after_claim) = std::sync::mpsc::channel();
    // Queued behind the claim: once it has run, the claim is written.
    drop(host.data.store.call(move |_| Ok(claimed.send(()).is_ok())).now_or_never());
    release.send(()).unwrap();
    // Waited for without yielding, so the actor has not gone on yet.
    after_claim.recv().unwrap();
    host.data.vault.lock();
    assert_eq!(steering.await.unwrap().unwrap_err().code, Code::VendorVaultLocked);
    assert!(host.vendor.steered().is_empty());
    host.stop().await;
}

// One thread: the close must not have got further than the request.
#[tokio::test]
async fn no_steer_is_sent_to_a_session_asked_to_close() {
    let (host, session) = running().await;
    host.vendor.close_gate.hold();
    host.service.live(&session).unwrap().request_close(CloseReason::UserRequest);
    assert_eq!(handed(&host, &session).await.unwrap().unwrap_err().code, Code::VendorSessionState);
    assert!(host.vendor.steered().is_empty());
    host.vendor.close_gate.release();
    host.stop().await;
}

// One thread: the steps below rely on it.
#[tokio::test]
async fn a_steer_asked_while_the_message_is_on_its_way_goes_into_its_turn() {
    let host = Host::start().await;
    let session = host.session().await;
    host.snapshots.gate.hold();
    let (service, message) = (Arc::clone(&host.service), text(&session, "hello"));
    let sending = tokio::spawn(async move { service.send_command("send-1", message).await });
    host.snapshots.gate.entered.notified().await;
    let (service, message) = (Arc::clone(&host.service), text(&session, "more"));
    let steering = tokio::spawn(async move { service.steer_command("steer-1", message).await });
    run_others().await;
    host.snapshots.gate.release();
    sending.await.unwrap().unwrap();
    steering.await.unwrap().unwrap();
    assert_eq!(host.vendor.steered(), ["turn-1:more"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_steer_goes_into_a_turn_whose_queued_messages_are_being_cancelled() {
    let (host, session) = running().await;
    *host.vendor.control_refused.lock().unwrap() = Some(turn_not_running);
    host.service.cancel_queued_command("cancel-0", &session).await.unwrap_err();
    // A cancel that was never written stops nothing.
    steer(&host, "steer-1", &session, "first").await.unwrap();
    host.vendor.control_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let cancelling = tokio::spawn(async move { service.cancel_queued_command("cancel-1", &id).await });
    host.vendor.control_gate.entered.notified().await;
    assert_eq!(steer(&host, "steer-2", &session, "while it stops").await.unwrap_err().code, Code::Canceled);
    host.vendor.control_gate.release();
    cancelling.await.unwrap().unwrap();
    // The turn runs until the vendor says it ended.
    assert_eq!(steer(&host, "steer-3", &session, "after it").await.unwrap_err().code, Code::Canceled);
    assert_eq!(host.vendor.steered(), ["turn-1:first"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_vendor_cannot_take_is_refused_before_the_command_is_claimed() {
    let (host, session) = running().await;
    host.report_handle(&session).await;
    host.vendor.no_images.store(true, Ordering::SeqCst);
    let image = || {
        let data = b"\x89PNG\r\n\x1a\n".to_vec();
        let file = Attachment { name: "a.png".to_owned(), media_type: "image/png".to_owned(), data: data.into(), note: String::new() };
        ops::Message { session_id: session.clone(), text: "look".to_owned(), attachments: vec![file], files: Vec::new() }
    };
    let steered = host.service.steer_command("steer-1", image()).await.unwrap_err();
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    let sent = host.service.send_command("send-2", image()).await.unwrap_err();
    assert_eq!((steered.code, sent.code), (Code::VendorUnsupported, Code::VendorUnsupported));
    assert!(host.vendor.steered().is_empty() && host.vendor.sent() == ["hello"]);
    // Neither command is claimed: after a restart only the stopped session refuses them.
    let (host, _dead) = host.crashed().await;
    let steered = host.service.steer_command("steer-1", image()).await.unwrap_err();
    assert_eq!(steered.code, Code::VendorSessionState);
    // The new vendor names its turns as the old one did: not one the store holds.
    host.vendor.turns.store(10, Ordering::SeqCst);
    host.service.send_command("send-2", image()).await.unwrap();
    assert_eq!(host.vendor.sent(), ["look"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_that_may_have_reached_the_vendor_keeps_steers_out_of_its_turn() {
    let (host, session) = running().await;
    // As after the vendor did not answer in time: the interrupt may have been written.
    *host.vendor.control_refused.lock().unwrap() = Some(|| Error::new(Code::DeadlineExceeded, "no answer"));
    host.service.cancel_queued_command("cancel-1", &session).await.unwrap_err();
    assert_eq!(steer(&host, "steer-1", &session, "after it").await.unwrap_err().code, Code::Canceled);
    assert!(host.vendor.steered().is_empty());
    host.stop().await;
}

#[path = "steer_placed.rs"]
mod placed;

/// A steer scales for long enough that its session may end and be resumed meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn a_steer_that_saw_a_send_of_an_earlier_run_never_lands_in_the_next() {
    let (host, session) = running().await;
    let saw = host.service.live(&session).unwrap().gate().sends;
    host.report_handle(&session).await;
    host.service.close_command("close-1", &session).await.unwrap();
    host.send("send-2", &session, "next").await.unwrap();
    let live = host.service.live(&session).unwrap();
    let claim = deliver::Claim::new("late", [0; 32]);
    let input = fugue_vendor_contract::Input { text: "late".to_owned(), ..Default::default() };
    let sent = super::sent::Sent::new("late".to_owned(), Vec::new(), Vec::new());
    let answer = live.call(|reply| Command::Steer { input, sent, claim, seen: Seen::Starting(saw), reply }).await.unwrap();
    assert_eq!(answer.unwrap_err().code, Code::VendorTurnNotActive);
    assert!(host.vendor.steered().is_empty());
    host.stop().await;
}
