//! A message into the running turn: once per command id, only into the turn the user saw, never
//! after a stop or a lock, and never sent again when the vendor may have it. No prompt is queued.

use std::sync::atomic::Ordering;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_transcript::{AssistantMessageContent, AssistantMessageMetadata, Content, Item, Kind, Metadata};
use fugue_vendor_contract::{session_closed, turn_not_running, Attachment, CloseReason, Observation, SteerReport, MAX_WAITING_STEERS};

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
    ops::Message { session_id: session.to_owned(), text: said.to_owned(), attachments: Vec::new() }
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
    // What a call taken while `turn-1` ran, or before any turn, hands the actor now.
    for (at, seen) in [Seen::Turn("turn-1".to_owned()), Seen::Nothing].into_iter().enumerate() {
        let claim = deliver::Claim::new(&format!("late-{at}"), [0; 32]);
        let input = fugue_vendor_contract::Input { text: "late".to_owned(), ..Default::default() };
        let answer = live.call(|reply| Command::Steer { input, claim, seen, reply }).await.unwrap();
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
        live.call(|reply| Command::Steer { input, claim, seen: Seen::Turn("turn-1".to_owned()), reply }).await.unwrap()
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
        let file = Attachment { name: "a.png".to_owned(), media_type: "image/png".to_owned(), data };
        ops::Message { session_id: session.clone(), text: "look".to_owned(), attachments: vec![file] }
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

/// An assistant text the vendor finished, under `turn`.
fn wrote(session: &str, turn: &str, id: &str) -> Observation {
    let item = Item {
        id: id.to_owned(),
        session_id: session.to_owned(),
        turn_id: turn.to_owned(),
        kind: Kind::AssistantMessage,
        metadata: Some(Metadata::AssistantMessage(AssistantMessageMetadata::default())),
        content: Some(Content::AssistantMessage(AssistantMessageContent { text: id.to_owned() })),
        ..Default::default()
    };
    Observation { records: vec![item], ..Default::default() }
}

/// What the vendor says became of the message `token`.
fn became(token: &str, taken: Option<&str>) -> Observation {
    let report = SteerReport { token: token.to_owned(), taken: taken.map(str::to_owned) };
    Observation { steer: Some(report), ..Default::default() }
}

/// The messages of the transcript in their order, each as `name turn status`; a message of the person by its text.
async fn placed(host: &Host, session: &str) -> Vec<String> {
    let records = host.transcripts.records();
    let mut out = Vec::new();
    for item in records.transcript(session, 0, 100).await.unwrap() {
        let name = match item.kind.as_str() {
            "assistant_message" => item.id.clone(),
            "user_message" => {
                let content = records.read_item(session, &item.id).await.unwrap().1.unwrap();
                String::from_utf8(content.reveal().clone()).unwrap().split('"').nth(3).unwrap().to_owned()
            }
            _ => continue,
        };
        let turn = if item.turn_id.starts_with("vendor-") { "vendor" } else { item.turn_id.as_str() };
        out.push(format!("{name} {turn} {}", item.metadata.status).trim_end().to_owned());
    }
    out
}

/// Until the vendor's last word is stored.
async fn settled(host: &Host, session: &str, expected: &[&str]) {
    let mut topic = host.hub.subscribe(&format!("transcript:{session}"), None).await.unwrap();
    loop {
        let seen = placed(host, session).await;
        if seen == expected {
            return;
        }
        let woken = tokio::time::timeout(Duration::from_secs(30), topic.next()).await;
        assert!(woken.is_ok(), "{seen:?} is not {expected:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steered_message_waits_and_then_stands_where_the_vendor_took_it() {
    let (host, session) = running().await;
    steer(&host, "steer-1", &session, "more").await.unwrap();
    assert_eq!(placed(&host, &session).await, ["hello turn-1", "more turn-1 awaiting_vendor"]);
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    settled(&host, &session, &["hello turn-1", "more turn-1 awaiting_vendor", "text turn-1"]).await;
    host.vendor.emit(became("steer-1", Some("turn-1")));
    host.vendor.emit(wrote(&session, "turn-1", "after"));
    settled(&host, &session, &["hello turn-1", "text turn-1", "more turn-1", "after turn-1"]).await;
    // Said again, it moves nothing.
    host.vendor.emit(became("steer-1", None));
    host.vendor.emit(wrote(&session, "turn-1", "last"));
    settled(&host, &session, &["hello turn-1", "text turn-1", "more turn-1", "after turn-1", "last turn-1"]).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_taken_after_its_turn_stands_in_the_turn_that_answers_it() {
    let (host, session) = running().await;
    steer(&host, "steer-1", &session, "more").await.unwrap();
    host.vendor.emit(wrote(&session, "turn-1", "story"));
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    let late = "vendor-11111111-1111-4111-8111-111111111111";
    host.vendor.emit(became("steer-1", Some(late)));
    host.vendor.emit(wrote(&session, late, "answer"));
    settled(&host, &session, &["hello turn-1", "story turn-1", "more vendor", "answer vendor"]).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_the_vendor_drops_is_not_delivered_and_one_it_never_takes_may_not_be() {
    let (host, session) = running().await;
    steer(&host, "steer-1", &session, "dropped").await.unwrap();
    steer(&host, "steer-2", &session, "closed on").await.unwrap();
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    host.vendor.emit(became("steer-1", None));
    let waits = "closed on turn-1 awaiting_vendor";
    settled(&host, &session, &["hello turn-1", waits, "text turn-1", "dropped turn-1 not_delivered"]).await;
    host.service.close_command("close-1", &session).await.unwrap();
    let after = ["hello turn-1", "text turn-1", "dropped turn-1 not_delivered", "closed on turn-1 delivery_unknown"];
    assert_eq!(placed(&host, &session).await, after);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_that_waited_when_the_host_died_may_not_be_delivered_after_the_resume() {
    let (host, session) = running().await;
    host.report_handle(&session).await;
    steer(&host, "steer-1", &session, "more").await.unwrap();
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    settled(&host, &session, &["hello turn-1", "more turn-1 awaiting_vendor", "text turn-1"]).await;
    // The fake records no process, so the start of the next host settles nothing and the resume does.
    let (host, _dead) = host.crashed().await;
    host.service.resume_command("resume-1", &session, host.target()).await.unwrap();
    settled(&host, &session, &["hello turn-1", "text turn-1", "more turn-1 delivery_unknown"]).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_of_a_session_held_back_may_not_be_delivered_and_no_longer_waits() {
    let host = Host::start().await;
    // A process no reap can read: the next host holds the session back.
    *host.vendor.pid.lock().unwrap() = fake::UNREAPABLE;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    steer(&host, "steer-1", &session, "more").await.unwrap();
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    settled(&host, &session, &["hello turn-1", "more turn-1 awaiting_vendor", "text turn-1"]).await;
    let (host, _dead) = host.crashed().await;
    assert_eq!(placed(&host, &session).await, ["hello turn-1", "text turn-1", "more turn-1 delivery_unknown"]);
    assert!(host.service.resume_command("resume-1", &session, host.target()).await.is_err(), "it is held back");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_past_the_most_that_may_wait_is_refused_and_none_is_given_up() {
    let (host, session) = running().await;
    for n in 0..MAX_WAITING_STEERS {
        steer(&host, &format!("steer-{n}"), &session, "more").await.unwrap();
    }
    let refused = steer(&host, "one-too-many", &session, "more").await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::TOO_MANY_WAITING));
    assert_eq!(host.vendor.steered().len(), MAX_WAITING_STEERS);
    // The vendor takes the oldest, which is still followed, and there is room again.
    host.vendor.emit(became("steer-1", Some("turn-1")));
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    loop {
        match steer(&host, "one-more", &session, "more").await {
            Ok(()) => break,
            Err(refused) => assert_eq!(refused.message(), failure::TOO_MANY_WAITING),
        }
        tokio::task::yield_now().await;
    }
    host.stop().await;
}
