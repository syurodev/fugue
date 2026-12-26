//! A message into the running turn: once per command id, only into the turn the user saw, never
//! after a stop or a lock, and never sent again when the vendor may have it. No prompt is queued.

use fugue_platform::errcode::Code;

use super::live::{Command, Seen};
use super::*;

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
    *host.vendor.steer_refused.lock().unwrap() = Some(true);
    assert_eq!(steer(&host, "steer-1", &session, "more").await.unwrap_err().code, Code::VendorTurnNotActive);
    *host.vendor.steer_refused.lock().unwrap() = Some(false);
    assert_eq!(steer(&host, "steer-2", &session, "more").await.unwrap_err().code, Code::Internal);
    let (host, _dead) = host.crashed().await;
    // Free: only the stopped session refuses it now.
    assert_eq!(steer(&host, "steer-1", &session, "more").await.unwrap_err().code, Code::VendorSessionState);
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
