//! Failures inside a running session: it must end recorded, give its slot back and prove what it
//! can about its process.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::sync::atomic::Ordering;

use fugue_platform::errcode::Code;
use fugue_process::{Reason, StopProof, StopStatus};
use fugue_transcript::{AssistantMessageContent, AssistantMessageMetadata, Content, Item, Kind, Metadata};
use fugue_vault::sealing::MAX_SESSION_PAYLOAD_TOTAL_BYTES;
use fugue_vendor_contract::Observation;

use super::*;

fn said(session: &str) -> Observation {
    let item = Item {
        id: "said-1".to_owned(),
        session_id: session.to_owned(),
        turn_id: "turn-1".to_owned(),
        kind: Kind::AssistantMessage,
        metadata: Some(Metadata::AssistantMessage(AssistantMessageMetadata::default())),
        content: Some(Content::AssistantMessage(AssistantMessageContent { text: "a long enough answer".to_owned() })),
        ..Default::default()
    };
    Observation { records: vec![item], ..Default::default() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panic_in_the_actor_ends_the_session_and_frees_it() {
    let host = Host::start().await;
    let home = host.data.dir.join("home/Fugue");
    fs::DirBuilder::new().mode(0o700).recursive(true).create(&home).unwrap();
    fs::write(home.join("config.toml"), "[host]\nper_account_sessions = 1\n").unwrap();
    let session = host.session().await;
    // Only the group of the leader was read as empty: proof enough that the tree is gone.
    *host.vendor.close_proof.lock().unwrap() = Some(StopProof { status: StopStatus::Unknown, reason: Reason::GroupEmpty });
    host.vendor.send_panics.store(true, Ordering::SeqCst);
    assert!(host.send("send-1", &session, "hello").await.is_err());
    host.until(&session, of("VendorSessionClosed")).await;
    let exited = host.journal(&session).await.into_iter().find(of("VendorProcessExited")).unwrap();
    assert_eq!(exited.metadata.stop_proof, "proved");
    assert_eq!(host.state(&session).await, "closed");
    assert_eq!(host.vendor.closes.load(Ordering::SeqCst), 1);
    // Its slot and its entry are free again.
    host.service.start_command("start-2", "claude", host.target()).await.unwrap();
    host.stop().await;
}

pub(super) async fn run_sql(host: &Host, sql: String) {
    let ran = host.data.store.call(move |conn| conn.execute(&sql, []).map_err(|err| db_error("arrange a failure", err)));
    ran.await.unwrap();
}

/// The actor failed on a write the journal holds part of; it must still record the end.
async fn ends_recorded(host: &Host, session: &str) {
    host.until(session, of("VendorSessionClosed")).await;
    assert_eq!(host.state(session).await, "closed");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_payload_limit_ends_the_turn_and_then_the_session() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let full = MAX_SESSION_PAYLOAD_TOTAL_BYTES - 1;
    run_sql(&host, format!("UPDATE vendor_sessions SET payload_bytes={full} WHERE session_id='{session}'")).await;
    host.vendor.emit(said(&session));
    let ended = host.until(&session, of("VendorTurnEnded")).await;
    assert_eq!(ended.metadata.outcome, "failed");
    ends_recorded(&host, &session).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_that_fails_after_a_committed_item_does_not_leave_the_session_running() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    // The stored item then cannot be read back, after its commit.
    let trigger = "CREATE TEMP TRIGGER unreadable AFTER INSERT ON vendor_transcript_items WHEN NEW.item_id='said-1'
                   BEGIN UPDATE vendor_transcript_items SET metadata='\"x\"' WHERE item_id=NEW.item_id; END";
    run_sql(&host, trigger.to_owned()).await;
    host.vendor.emit(said(&session));
    ends_recorded(&host, &session).await;
    host.stop().await;
}

// One thread: the failed stop must reach the actor before the close does.
#[tokio::test]
async fn a_stop_during_a_close_does_not_record_the_turn_as_unknown() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.close_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let closing = tokio::spawn(async move { service.close_command("close-1", &id).await });
    host.vendor.close_gate.entered.notified().await;
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    host.vendor.interrupted.notified().await;
    run_others().await;
    host.vendor.close_gate.release();
    assert!(closing.await.unwrap().unwrap());
    let ended = host.until(&session, of("VendorTurnEnded")).await;
    assert_eq!(ended.metadata.outcome, "interrupted");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panic_while_a_failure_is_recorded_still_frees_the_session() {
    let host = Host::start().await;
    let session = host.session().await;
    let live = host.service.live(&session).unwrap();
    host.vendor.send_panics.store(true, Ordering::SeqCst);
    host.vendor.close_panics.store(true, Ordering::SeqCst);
    assert!(host.send("send-1", &session, "hello").await.is_err());
    tokio::time::timeout(Duration::from_secs(30), live.wait()).await.unwrap();
    assert!(host.service.live(&session).is_none(), "the entry was kept");
    host.stop().await;
}

/// The vendor may have the text: a resend under a new id would deliver it twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_panic_inside_a_send_answers_that_the_delivery_is_unknown() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.send_panics.store(true, Ordering::SeqCst);
    let failed = host.send("send-1", &session, "hello").await.unwrap_err();
    assert_eq!(failed.code, Code::VendorDeliveryUnknown);
    host.stop().await;
}

/// Each write that follows the vendor taking a message.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_the_vendor_took_and_the_host_cannot_record_answers_unknown() {
    let writes =
        ["INSERT ON vendor_turns", "INSERT ON vendor_transcript_items", "UPDATE ON vendor_sessions WHEN NEW.permission_mode = 'plan'"];
    for write in writes {
        let host = Host::start().await;
        let session = host.session().await;
        "plan".clone_into(&mut host.vendor.mode.lock().unwrap());
        let trigger = format!("CREATE TEMP TRIGGER refused BEFORE {write} BEGIN SELECT RAISE(ABORT, 'refused'); END");
        run_sql(&host, trigger).await;
        let failed = host.send("send-1", &session, "hello").await.unwrap_err();
        assert_eq!(failed.code, Code::VendorDeliveryUnknown, "{write}");
        assert_eq!(host.vendor.sent(), ["hello"]);
        host.stop().await;
    }
}

/// A close the user asked for is answered as done, so it is stored as theirs also when one of its
/// writes fails: a session left detached would offer a resume of what they closed.
#[tokio::test(flavor = "multi_thread")]
async fn a_requested_close_with_a_failed_write_is_still_their_close() {
    let host = Host::start().await;
    let session = host.session().await;
    host.report_handle(&session).await;
    let trigger = "CREATE TEMP TRIGGER no_mode BEFORE UPDATE OF permission_mode ON vendor_sessions
                   WHEN NEW.permission_mode='plan' BEGIN SELECT RAISE(ABORT, 'arranged'); END";
    run_sql(&host, trigger.to_owned()).await;
    *host.vendor.mode.lock().unwrap() = "plan".to_owned();
    assert!(host.service.close_command("close-1", &session).await.unwrap());
    assert!(host.log().contains("vendor session actor stopped"), "the write did not fail: {}", host.log());
    let row = host.transcripts.records().snapshot(&session).await.unwrap();
    assert_eq!((row.state.as_str(), row.close_reason.as_str()), ("closed", "user_request"));
    assert!(!host.journal(&session).await.iter().any(|event| event.metadata.state == "detached"));
    host.stop().await;
}

/// A mode the vendor changed and the actor has not stored yet is stored also when the session ends
/// through a failed write: a resume sets the stored one.
#[tokio::test(flavor = "multi_thread")]
async fn a_mode_the_vendor_changed_is_stored_when_a_failed_write_ends_the_session() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let trigger = "CREATE TEMP TRIGGER unreadable AFTER INSERT ON vendor_transcript_items WHEN NEW.item_id='said-1'
                   BEGIN UPDATE vendor_transcript_items SET metadata='\"x\"' WHERE item_id=NEW.item_id; END";
    run_sql(&host, trigger.to_owned()).await;
    // Changed with no frame that says so: only the end of the session reads it.
    *host.vendor.mode.lock().unwrap() = "plan".to_owned();
    host.vendor.emit(said(&session));
    ends_recorded(&host, &session).await;
    let stored = host.transcripts.records().snapshot(&session).await.unwrap().permission_mode;
    assert_eq!(stored, "plan");
    host.stop().await;
}
