//! An answer the adapter settles only when its session ends is stored before the end is (FUG-667).

use fugue_platform::redact::Secret;
use fugue_transcript::{AssistantMessageContent, AssistantMessageMetadata, Content, Item, Kind, Metadata};
use fugue_vendor_contract::Observation;

use super::*;

/// A part of an answer, cut off, under `turn`.
fn part(session: &str, turn: &str, id: &str) -> Observation {
    let metadata = AssistantMessageMetadata { cut_off: true, ..Default::default() };
    let item = Item {
        id: id.to_owned(),
        session_id: session.to_owned(),
        turn_id: turn.to_owned(),
        kind: Kind::AssistantMessage,
        metadata: Some(Metadata::AssistantMessage(metadata)),
        content: Some(Content::AssistantMessage(AssistantMessageContent { text: id.to_owned() })),
        ..Default::default()
    };
    Observation { records: vec![item], ..Default::default() }
}

/// `id status` of each stored answer.
async fn answers(host: &Host, session: &str) -> Vec<String> {
    let items = host.transcripts.records().transcript(session, 0, 100).await.unwrap();
    let answers = items.into_iter().filter(|item| item.kind == "assistant_message");
    answers.map(|item| format!("{} {}", item.id, item.metadata.status)).collect()
}

/// A running turn whose adapter settles `parts` parts of an answer while the process stops.
async fn settling(parts: usize) -> (Host, String, Vec<String>) {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let ids: Vec<String> = (0..parts).map(|n| format!("part-{n:02}")).collect();
    *host.vendor.at_close.lock().unwrap() = ids.iter().map(|id| part(&session, "turn-1", id)).collect();
    let stored = ids.iter().map(|id| format!("{id} cut_off")).collect();
    (host, session, stored)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_close_stores_what_the_adapter_settled_before_it_records_the_close() {
    let (host, session, stored) = settling(20).await;
    host.service.close_command("close-1", &session).await.unwrap();
    assert_eq!(answers(&host, &session).await, stored);
    let journal = host.journal(&session).await;
    let last_item = journal.iter().rposition(of("TranscriptItemRecorded")).unwrap();
    let turn_end = journal.iter().position(of("VendorTurnEnded")).unwrap();
    assert!(last_item < turn_end, "{last_item} {turn_end}");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopping_host_stores_what_the_adapter_settled() {
    let (host, session, stored) = settling(20).await;
    host.service.close(Duration::from_secs(10)).await;
    let host = host.restart().await;
    assert_eq!(answers(&host, &session).await, stored);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_that_exits_leaves_what_the_adapter_settled() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(part(&session, "turn-1", "part"));
    host.vendor.crash();
    host.until(&session, of("VendorSessionClosed")).await;
    assert_eq!(answers(&host, &session).await, ["part cut_off"]);
    host.stop().await;
}

/// The CLI speaks with no turn running, as after a background task: the answer is stored once,
/// in a turn of the vendor's own that is opened and ended once, also when the CLI then exits.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_cli_says_by_itself_is_one_vendor_turn_opened_and_ended_once() {
    let own = "vendor-01a2b54b-a10d-7703-a1a5-1f9bd3e7263b";
    for exits in [false, true] {
        let host = Host::start().await;
        let session = host.session().await;
        host.send("send-1", &session, "hello").await.unwrap();
        host.vendor.emit(completed("turn-1"));
        host.until(&session, of("VendorTurnEnded")).await;
        let mut said = part(&session, own, "late");
        if exits {
            host.vendor.emit(said);
            host.vendor.crash();
            host.until(&session, of("VendorSessionClosed")).await;
            // No turn of the host's was running: the notice of the exit is stored all the same.
            let items = host.transcripts.records().transcript(&session, 0, 100).await.unwrap();
            let notice = items.iter().find(|item| item.kind == "notice").unwrap();
            let content = host.transcripts.records().open_payload(&session, &notice.payload_id).await.unwrap();
            let text = String::from_utf8_lossy(content.reveal()).into_owned();
            assert!(text.contains("The vendor process exited by itself with exit code 7."), "{text}");
        } else {
            said.records[0].metadata = Some(Metadata::AssistantMessage(AssistantMessageMetadata::default()));
            host.vendor.emit(said);
            host.vendor.emit(completed(own));
            host.until(&session, |event| event.kind == "VendorTurnEnded" && event.metadata.turn_id == own).await;
        }
        let status = if exits { "cut_off" } else { "" };
        assert_eq!(answers(&host, &session).await, [format!("late {status}")], "exits: {exits}");
        let items = host.transcripts.records().transcript(&session, 0, 100).await.unwrap();
        let said = items.iter().find(|item| item.id == "late").unwrap();
        assert_eq!(said.turn_origin, "vendor", "exits: {exits}");
        let journal = host.journal(&session).await;
        let of_own = |kind: &'static str| journal.iter().filter(move |event| event.kind == kind && event.metadata.turn_id == own);
        let origins: Vec<&str> = of_own("VendorTurnStarted").map(|event| event.metadata.turn_origin.as_str()).collect();
        assert_eq!((origins, of_own("VendorTurnEnded").count()), (vec!["vendor"], 1), "exits: {exits}");
        host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_is_told_to_hold_no_text_while_the_vault_is_locked() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.data.vault.lock();
    let told = |hold: bool| {
        let vendor = Arc::clone(&host.vendor);
        async move {
            while vendor.holds.lock().unwrap().last() != Some(&hold) {
                tokio::task::yield_now().await;
            }
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(30), told(false)).await.is_ok());
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(30), told(true)).await.is_ok());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_the_actor_missed_while_busy_still_drops_the_held_text() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    // A steer the vendor does not answer holds the actor.
    host.vendor.steer_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let steering = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "more".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.steer_command("steer-1", message).await
    });
    host.vendor.steer_gate.entered.notified().await;
    host.data.vault.lock();
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.vendor.holds.lock().unwrap().clear();
    host.vendor.steer_gate.release();
    let told = async {
        while host.vendor.holds.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), told).await.unwrap();
    let _ = steering.await.unwrap();
    assert_eq!(host.vendor.holds.lock().unwrap()[..2], [false, true]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_part_settled_with_no_turn_running_is_stored_once_in_a_vendor_turn_that_ends() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    // A background answer, and a subagent's text under the turn that ended.
    let own = "vendor-01a2b54b-a10d-7703-a1a5-1f9bd3e7263b";
    *host.vendor.at_close.lock().unwrap() = vec![part(&session, own, "late"), part(&session, "turn-1", "under")];
    host.service.close_command("close-1", &session).await.unwrap();
    assert_eq!(answers(&host, &session).await, ["late cut_off", "under cut_off"]);
    let journal = host.journal(&session).await;
    let count = |kind: &str| journal.iter().filter(|event| event.kind == kind).count();
    assert_eq!((count("VendorTurnStarted"), count("VendorTurnEnded")), (2, 2));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_part_settled_while_the_vault_is_locked_leaves_no_mark() {
    let (host, session, _) = settling(3).await;
    host.data.vault.lock();
    host.service.close_command("close-1", &session).await.unwrap();
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert_eq!(answers(&host, &session).await, Vec::<String>::new());
    assert!(host.log().contains("vendor item dropped kind=assistant_message reason=vault_locked"), "{}", host.log());
    host.stop().await;
}

// One thread: both are said before the actor reads, so they are read as one group.
#[tokio::test]
async fn a_part_read_with_others_while_the_vault_is_locked_is_not_stored() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let mut whole = part(&session, "turn-1", "whole");
    whole.records[0].metadata = Some(Metadata::AssistantMessage(AssistantMessageMetadata::default()));
    host.vendor.emit(part(&session, "turn-1", "part-00"));
    host.vendor.emit(whole);
    host.data.vault.lock();
    host.until(&session, |event| event.metadata.item_id == "whole").await;
    assert_eq!(answers(&host, &session).await, ["whole "]);
    assert!(host.log().contains("vendor item dropped kind=assistant_message reason=vault_locked"), "{}", host.log());
    host.stop().await;
}
