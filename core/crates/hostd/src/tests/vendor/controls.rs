//! The live controls: checked by the host, sent right after the vault was asked, recorded only
//! once the vendor confirmed, one change after another, and no reading that never ends.

use std::sync::atomic::Ordering;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::Model;

use super::super::controls::Action;
use super::*;

async fn model(host: &Host, session: &str) -> (String, String, String) {
    let info = host.transcripts.records().snapshot(session).await.unwrap();
    (info.model, info.effort, info.permission_mode)
}

/// Lets a call spawned before get as far as it can: the store answers in order.
async fn settle(host: &Host, session: &str) {
    for _ in 0..4 {
        host.state(session).await;
        run_others().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mode_is_checked_by_the_host_and_recorded_only_when_the_vendor_confirms() {
    let host = Host::start().await;
    let session = host.session().await;
    let service = &host.service;
    for mode in ["bypassPermissions", "", "anything"] {
        let refused = service.set_mode_command(&format!("bad-{mode}"), &session, mode).await.unwrap_err();
        assert_eq!(refused.code, Code::VendorInvalidMode);
    }
    host.data.vault.lock();
    assert_eq!(service.set_mode_command("locked", &session, "auto").await.unwrap_err().code, Code::VendorVaultLocked);
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert!(host.vendor.controls().is_empty());

    host.vendor.control_fails.store(true, Ordering::SeqCst);
    let failed = service.set_mode_command("fails", &session, "auto").await.unwrap_err();
    assert!(!failed.message().contains(SECRET) && !host.log().contains(SECRET), "{}", failed.message());
    assert_eq!(model(&host, &session).await.2, "");

    host.vendor.control_fails.store(false, Ordering::SeqCst);
    let view = service.set_mode_command("plan", &session, "plan").await.unwrap();
    let again = service.set_mode_command("plan", &session, "plan").await.unwrap();
    assert_eq!((view.permission_mode.as_str(), again.permission_mode.as_str()), ("plan", "plan"));
    assert_eq!(model(&host, &session).await.2, "plan");
    assert_eq!(host.vendor.controls(), ["mode auto", "mode plan"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_control_reaches_a_session_that_is_closing_or_stopped() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.close_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let closing = tokio::spawn(async move { service.close_command("close-1", &id).await });
    host.vendor.close_gate.entered.notified().await;
    let refused = host.service.set_mode_command("mode-1", &session, "auto").await.unwrap_err();
    assert_eq!(refused.code, Code::VendorSessionState);
    host.vendor.close_gate.release();
    closing.await.unwrap().unwrap();
    let stopped = host.service.set_model_command("model-1", &session, "opus").await.unwrap_err();
    assert_eq!(stopped.code, Code::VendorSessionNotFound);
    assert!(host.vendor.controls().is_empty());
    host.stop().await;
}

// One thread: the steps below rely on it.
#[tokio::test]
async fn a_change_waits_for_the_one_before_it_and_asks_the_vault_when_its_turn_comes() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.control_gate.hold();
    let change = |command: &'static str, chosen: &'static str| {
        let (service, id) = (Arc::clone(&host.service), session.clone());
        tokio::spawn(async move { service.set_model_command(command, &id, chosen).await })
    };
    let first = change("model-1", "first");
    host.vendor.control_gate.entered.notified().await;
    let second = change("model-2", "second");
    settle(&host, &session).await;
    assert_eq!(host.vendor.controls(), ["model first"]);
    host.data.vault.lock();
    host.vendor.control_gate.release();
    first.await.unwrap().unwrap();
    assert_eq!(second.await.unwrap().unwrap_err().code, Code::VendorVaultLocked);
    assert_eq!(host.vendor.controls(), ["model first"]);
    assert_eq!(model(&host, &session).await.0, "first");
    host.stop().await;
}

fn listed(id: &str, is_default: bool, efforts: &[&str]) -> Model {
    let efforts = efforts.iter().map(|effort| (*effort).to_owned()).collect();
    Model { id: id.to_owned(), label: id.to_owned(), is_default, efforts, efforts_known: true }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_effort_the_model_does_not_offer_is_refused_and_reset_when_the_model_changes() {
    let host = Host::start().await;
    *host.vendor.models.lock().unwrap() = vec![listed("big", true, &["low", "high"]), listed("small", false, &["low"])];
    let session = host.session().await;
    let service = &host.service;
    host.data.vault.lock();
    assert_eq!(service.set_effort_command("e0", &session, "low").await.unwrap_err().code, Code::VendorVaultLocked);
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert_eq!(host.vendor.listed.load(Ordering::SeqCst), 0, "models were listed for a locked vault");
    assert_eq!(service.set_effort_command("e1", &session, "extreme").await.unwrap_err().code, Code::VendorInvalidEffort);
    assert_eq!(service.set_effort_command("e2", &session, "max").await.unwrap_err().code, Code::VendorInvalidEffort);
    assert!(host.vendor.controls().is_empty());
    assert_eq!(service.set_effort_command("e3", &session, "high").await.unwrap().effort, "high");
    let view = service.set_model_command("m1", &session, "small").await.unwrap();
    assert_eq!((view.model.as_str(), view.effort.as_str()), ("small", ""));
    assert_eq!(model(&host, &session).await.1, "");
    // Said to the composer until the next choice.
    let note = service.activity.effort_note(&session, "");
    assert!(note.contains("high") && note.contains("small"), "{note}");
    assert_eq!(service.set_effort_command("e4", &session, "high").await.unwrap_err().code, Code::VendorInvalidEffort);
    assert_eq!(host.vendor.controls(), ["effort high", "model small", "effort "]);
    service.set_effort_command("e5", &session, "low").await.unwrap();
    assert_eq!(service.activity.effort_note(&session, "low"), "");
    assert_eq!(service.activity.effort_note(&session, ""), "");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_listing_is_logged_without_a_name() {
    let host = Host::start().await;
    host.vendor.listing_fails.store(true, Ordering::SeqCst);
    let session = host.session().await;
    host.service.set_effort_command("e1", &session, "high").await.unwrap();
    let log = host.log();
    assert!(log.contains("vendor model listing ended reason=failed models=0 elapsed_ms="), "{log}");
    assert!(!log.contains("secret-model-name"));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_queued_messages_of_the_vendor_are_withdrawn_beside_the_actor() {
    let host = Host::start().await;
    let session = host.session().await;
    let idle = host.service.cancel_queued_command("c1", &session).await.unwrap_err();
    assert_eq!(idle.code, Code::VendorTurnNotActive);
    host.send("send-1", &session, "hello").await.unwrap();
    // The actor is held by a steer the vendor does not answer.
    host.vendor.steer_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let steering = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "more".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.steer_command("steer-1", message).await
    });
    host.vendor.steer_gate.entered.notified().await;
    let receipt = host.service.cancel_queued_command("c2", &session).await.unwrap();
    assert_eq!(receipt.cancelled, ["m1"]);
    assert_eq!(host.vendor.controls(), ["cancel queued turn-1"]);
    host.vendor.steer_gate.release();
    steering.await.unwrap().unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_other_controls_reach_the_vendor_once_for_a_command_id() {
    let host = Host::start().await;
    let session = host.session().await;
    let service = &host.service;
    let code = "https://localhost/cb?code=oauth-code-1";
    for _ in 0..2 {
        service.action_command("a1", &session, Action::McpReconnect("docs".to_owned())).await.unwrap();
        service.action_command("a2", &session, Action::McpToggle("docs".to_owned(), false)).await.unwrap();
        service.action_command("a3", &session, Action::StopTask("t1".to_owned())).await.unwrap();
        let callback = Action::McpCallback("docs".to_owned(), Secret::new(code.to_owned()));
        service.action_command("a4", &session, callback).await.unwrap();
        let auth = service.authenticate_command("a5", &session, "docs".to_owned()).await.unwrap();
        assert!(auth.callback_expected && auth.auth_url.reveal().starts_with("https://login.example"));
        assert!(service.background_command("a6", &session, "tool-1".to_owned()).await.unwrap());
    }
    assert_eq!(service.context_usage(&session).await.unwrap().used_tokens, 5);
    assert!(service.mcp_status(&session).await.unwrap().is_empty());
    let other = service.action_command("a2", &session, Action::McpToggle("docs".to_owned(), true)).await.unwrap_err();
    assert_eq!(other.code, Code::VendorCommandConflict);
    let sent = ["reconnect docs", "toggle docs false", "stop task t1", "callback docs", "authenticate docs", "background tool-1", "usage"];
    assert_eq!(host.vendor.controls()[..7], sent);
    assert!(!host.log().contains("oauth-code-1") && !host.log().contains("login.example"));
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_reading_the_vendor_does_not_answer_ends_and_holds_nothing_up() {
    let host = Host::start().await;
    let session = host.session().await;
    let frozen = freeze_time();
    host.vendor.control_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let reading = tokio::spawn(async move { service.context_usage(&id).await });
    host.vendor.control_gate.entered.notified().await;
    // The actor goes on: a message is delivered while the reading waits.
    host.send("send-1", &session, "hello").await.unwrap();
    tokio::time::advance(Duration::from_secs(5) + Duration::from_millis(2)).await;
    assert_eq!(reading.await.unwrap().unwrap_err().code, Code::DeadlineExceeded);
    host.vendor.control_gate.release();
    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}

// One thread: the steps below rely on it.
#[tokio::test]
async fn queued_messages_are_cancelled_also_while_a_message_is_on_its_way() {
    let host = Host::start().await;
    let session = host.session().await;
    let send = |command: &'static str| {
        let (service, id) = (Arc::clone(&host.service), session.clone());
        tokio::spawn(async move {
            let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
            service.send_command(command, message).await
        })
    };
    // Not at the vendor yet: it is kept back.
    host.snapshots.gate.hold();
    let sending = send("send-1");
    host.snapshots.gate.entered.notified().await;
    let receipt = host.service.cancel_queued_command("c1", &session).await.unwrap();
    assert!(receipt.cancelled.is_empty());
    host.snapshots.gate.release();
    assert_eq!(sending.await.unwrap().unwrap_err().code, Code::Canceled);
    assert!(host.vendor.sent().is_empty() && host.vendor.controls().is_empty());
    // With the vendor, which has not answered the send: its turn is the one stopped.
    host.vendor.send_gate.hold();
    let sending = send("send-2");
    host.vendor.send_gate.entered.notified().await;
    host.service.cancel_queued_command("c2", &session).await.unwrap();
    assert_eq!(host.vendor.controls(), ["cancel queued turn-1"]);
    host.vendor.send_gate.release();
    sending.await.unwrap().unwrap();
    host.stop().await;
}
