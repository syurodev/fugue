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
