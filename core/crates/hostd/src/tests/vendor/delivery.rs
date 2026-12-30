//! Delivering a message: once per command id, no false timeout, never to a locked vault, and
//! nothing of the vendor's error text outward.

use std::sync::atomic::Ordering;

use fugue_platform::errcode::Code;

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_command_id_is_delivered_once_also_after_a_restart() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    host.send("send-1", &session, "hello").await.unwrap();
    assert_eq!(host.vendor.sent(), ["hello"]);

    // The memory of the command is gone: the stored claim answers, and nothing is resumed.
    let host = host.restart().await;
    host.send("send-1", &session, "hello").await.unwrap();
    assert_eq!(host.vendor.sent(), ["hello"]);
    assert_eq!(host.state(&session).await, "detached");
    let other = host.send("send-1", &session, "something else").await.unwrap_err();
    assert_eq!(other.code, Code::VendorCommandConflict);
    host.stop().await;
}

/// A start that is asked again starts no second CLI, a live session is resumed by nothing, and
/// the `vendor-sessions` topic lists the one session as it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_asked_again_is_the_same_session_and_the_topic_lists_it() {
    let host = Host::start().await;
    let session = host.session().await;
    let again = host.service.start_command("start-1", "claude", host.target()).await.unwrap();
    assert_eq!((again.session_id.as_str(), host.vendor.specs.lock().unwrap().len()), (session.as_str(), 1));
    let refused = host.service.resume_command("resume-0", &session, host.target()).await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, "vendor session operation failed"));
    assert_eq!(host.vendor.specs.lock().unwrap().len(), 1);
    let rows = async || {
        let mut topic = host.hub.subscribe("vendor-sessions", None).await.unwrap();
        let (snapshot, _) = topic.take_snapshot().unwrap();
        let snapshot: serde_json::Value = serde_json::from_slice(&snapshot).unwrap();
        let of = |row: &serde_json::Value| ["session_id", "vendor", "state", "workspace_id"].map(|key| row[key].clone());
        snapshot["sessions"].as_array().unwrap().iter().map(of).collect::<Vec<_>>()
    };
    let listed = |state: &str| [[session.as_str(), "claude", state, host.data.workspace.as_str()].map(serde_json::Value::from)];
    assert_eq!(rows().await, listed("ready"));
    host.service.close_command("close-1", &session).await.unwrap();
    assert_eq!(rows().await, listed("closed"));
    host.stop().await;
}

/// Timers fire on whole milliseconds, rounded up.
const TICK: Duration = Duration::from_millis(2);

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_that_was_not_recorded_answers_unknown_after_a_restart() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.send_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    host.vendor.send_gate.entered.notified().await;

    // The host dies with the message at the vendor.
    let host = host.restart().await;
    let again = host.send("send-1", &session, "hello").await.unwrap_err();
    assert_eq!(again.code, Code::VendorDeliveryUnknown);
    assert_eq!(host.vendor.sent(), ["hello"]);
    sending.abort();
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_slow_start_snapshot_is_not_a_timeout() {
    let host = Host::start().await;
    let session = host.session().await;
    let frozen = freeze_time();
    host.snapshots.gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    host.snapshots.gate.entered.notified().await;
    // The whole snapshot cap: the message still goes, and the call still waits for it.
    tokio::time::advance(deliver::SNAPSHOT_CAP + TICK).await;
    sending.await.unwrap().unwrap();
    assert_eq!(host.vendor.sent(), ["hello"]);
    assert!(host.log().contains("vendor turn start snapshot elapsed_ms=1000"), "{}", host.log());
    assert!(host.log().contains("timed_out=true"), "{}", host.log());
    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_vendor_that_never_answers_ends_as_unknown_and_nothing_is_resent() {
    let host = Host::start().await;
    let session = host.session().await;
    let frozen = freeze_time();
    host.vendor.send_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    host.vendor.send_gate.entered.notified().await;
    tokio::time::advance(command::ANSWER_LIMIT + TICK).await;
    let waiting = sending.await.unwrap().unwrap_err();
    assert_eq!(waiting.code, Code::DeadlineExceeded);
    tokio::time::advance(deliver::DELIVERY_LIMIT + TICK).await;
    let outcome = host.send("send-1", &session, "hello").await.unwrap_err();
    assert_eq!(outcome.code, Code::VendorDeliveryUnknown);
    assert_eq!(host.vendor.sent(), ["hello"]);
    assert_eq!(host.state(&session).await, "closed");
    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_delivery_is_given_up_after_two_minutes_and_not_before() {
    let host = Host::start().await;
    let session = host.session().await;
    let frozen = freeze_time();
    host.vendor.send_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    host.vendor.send_gate.entered.notified().await;
    tokio::time::advance(Duration::from_secs(119)).await;
    run_others().await;
    assert_eq!(host.vendor.closes.load(Ordering::SeqCst), 0);
    tokio::time::advance(Duration::from_secs(2)).await;
    run_others().await;
    assert!(host.vendor.closes.load(Ordering::SeqCst) > 0);
    let _ = sending.await.unwrap();
    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_locked_after_the_message_was_accepted_keeps_it_from_the_vendor() {
    let host = Host::start().await;
    let session = host.session().await;
    host.snapshots.gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    host.snapshots.gate.entered.notified().await;
    host.data.vault.lock();
    host.snapshots.gate.release();
    assert_eq!(sending.await.unwrap().unwrap_err().code, Code::VendorVaultLocked);
    assert!(host.vendor.sent().is_empty());
    assert!(!host.journal(&session).await.iter().any(of("VendorTurnStarted")));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_caller_that_goes_away_does_not_stop_the_delivery() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.send_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    host.vendor.send_gate.entered.notified().await;
    sending.abort();
    assert!(sending.await.unwrap_err().is_cancelled());
    host.vendor.send_gate.release();
    host.until(&session, of("TranscriptItemRecorded")).await;
    host.send("send-1", &session, "hello").await.unwrap();
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vendor_error_reaches_no_client_and_no_log() {
    let host = Host::start().await;
    let session = host.session().await;
    *host.vendor.send_error.lock().unwrap() = Some(format!("wire said {SECRET}"));
    let failed = host.send("send-1", &session, "hello").await.unwrap_err();
    assert!(!failed.message().contains(SECRET) && !failed.message().contains("wire"), "{}", failed.message());
    let log = host.log();
    assert!(log.contains("vendor turn send failed"));
    assert!(!log.contains(SECRET) && !log.contains("wire said"));
    host.stop().await;
}
