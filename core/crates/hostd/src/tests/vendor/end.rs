//! How sessions end, what belongs to a vendor's process tree, and what the host does with what
//! the vendor sends.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::sync::atomic::Ordering;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use fugue_transcript::Kind;
use fugue_vendor_contract::{Observation, Partial, RequestDetail, ServerRequest, ServerRequestKind};

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_vendor_that_crashes_mid_turn_closes_the_session_with_a_masked_notice() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    *host.vendor.stderr.lock().unwrap() = format!("fatal: token {SECRET} refused").into_bytes();
    host.vendor.crash();
    host.until(&session, of("VendorSessionClosed")).await;
    let ended = host.journal(&session).await.into_iter().find(of("VendorTurnEnded")).unwrap();
    assert_eq!(ended.metadata.outcome, "unknown");
    let row = host.transcripts.records().snapshot(&session).await.unwrap();
    assert_eq!((row.state.as_str(), row.close_reason.as_str()), ("closed", "vendor_exit"));
    let items = host.transcripts.records().transcript(&session, 0, 100).await.unwrap();
    let notice = items.iter().find(|item| item.kind == "notice").unwrap();
    let content = host.transcripts.records().open_payload(&session, &notice.payload_id).await.unwrap();
    let text = String::from_utf8_lossy(content.reveal()).into_owned();
    assert!(text.contains("exit code 7") && text.contains("fatal: token"), "{text}");
    assert!(!text.contains(SECRET), "the stored secret was not masked");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_stops_closes_its_live_sessions() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.service.close(Duration::from_secs(10)).await;
    let row = host.transcripts.records().snapshot(&session).await.unwrap();
    assert_eq!((row.state.as_str(), row.close_reason.as_str(), row.stop_proof.as_str()), ("closed", "host_stop", "proved"));
    // Cut off, not stopped by the user: the banner of the session says that it may not have
    // finished.
    let ended = host.journal(&session).await.into_iter().find(of("VendorTurnEnded")).unwrap();
    assert_eq!(ended.metadata.outcome, "unknown");
    assert_eq!(host.transcripts.records().last_turn_outcome(&session).await.unwrap(), "unknown");
    // Nothing starts afterwards.
    assert!(host.service.start_command("start-2", "claude", host.target()).await.is_err());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_vendor_tree_is_refused_from_the_spawn_until_it_is_empty() {
    let host = Host::start().await;
    *host.vendor.pid.lock().unwrap() = 4242;
    host.vendor.start_gate.hold();
    let (service, target) = (Arc::clone(&host.service), host.target());
    let starting = tokio::spawn(async move { service.start_command("start-1", "claude", target).await });
    host.vendor.start_gate.entered.notified().await;
    assert!(host.service.owns_peer(4242).await.unwrap(), "refused while still starting");
    assert!(!host.service.owns_peer(4243).await.unwrap());
    host.vendor.start_gate.release();
    let session = starting.await.unwrap().unwrap().session_id;
    assert!(host.service.owns_peer(4242).await.unwrap());
    assert!(!host.vendor.events_dropped.load(Ordering::SeqCst), "the observations must be held while the session runs");
    assert!(host.service.close_command("close-1", &session).await.unwrap());
    assert!(!host.service.owns_peer(4242).await.unwrap());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_live_text_is_let_go_before_the_next_frame() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let mut text = String::new();
    for part in ["one ", "two ", "three"] {
        text.push_str(part);
        let partial = Partial { item_id: "said".to_owned(), kind: Kind::AssistantMessage, text: Arc::new(text.clone()) };
        // The fake vendor asserts on its next read that the host no longer holds this.
        host.vendor.emit(Observation { partial: Some(partial), ..Default::default() });
    }
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_of_the_vendor_is_refused_and_the_session_goes_on() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let request = ServerRequest {
        request_id: "ask-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        item_id: String::new(),
        worker_id: String::new(),
        asker: fugue_vendor_contract::Asker::Lead,
        method: "can_use_tool".to_owned(),
        kind: ServerRequestKind::Confirm,
        summary: String::new(),
        detail: RequestDetail::default(),
        options: Vec::new(),
        option_details: Vec::new(),
        questions: Vec::new(),
        question_options: Vec::new(),
        allow_free_text: false,
    };
    host.vendor.emit(Observation { server_request: Some(request), ..Default::default() });
    host.vendor.resolved.notified().await;
    assert_eq!(*host.vendor.decisions.lock().unwrap(), [("ask-1".to_owned(), false, true)]);
    host.vendor.emit(completed("turn-1"));
    let ended = host.until(&session, of("VendorTurnEnded")).await;
    assert_eq!(ended.metadata.outcome, "completed");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_lock_stops_the_running_turn_and_the_session_waits() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.data.vault.lock();
    host.vendor.interrupted.notified().await;
    host.vendor.emit(completed("turn-1"));
    let ended = host.until(&session, of("VendorTurnEnded")).await;
    assert_eq!((ended.metadata.outcome.as_str(), ended.metadata.state.as_str()), ("interrupted", "waiting"));
    assert_eq!(host.send("send-2", &session, "more").await.unwrap_err().code, Code::VendorVaultLocked);
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.until(&session, |event| event.sequence > ended.sequence && event.metadata.state == "ready").await;
    host.send("send-3", &session, "again").await.unwrap();
    assert_eq!(host.vendor.sent(), ["hello", "again"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_beyond_the_session_cap_is_refused() {
    let host = Host::start().await;
    let home = host.data.dir.join("home/Fugue");
    fs::DirBuilder::new().mode(0o700).recursive(true).create(&home).unwrap();
    fs::write(home.join("config.toml"), "[host]\nper_account_sessions = 1\n").unwrap();
    let session = host.session().await;
    let refused = host.service.start_command("start-2", "claude", host.target()).await.unwrap_err();
    assert_eq!(refused.code, Code::VendorCapacity);
    // A closed session gives its place back.
    assert!(host.service.close_command("close-1", &session).await.unwrap());
    host.service.start_command("start-3", "claude", host.target()).await.unwrap();
    host.stop().await;
}
