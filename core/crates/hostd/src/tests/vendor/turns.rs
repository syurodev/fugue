//! What a resume, a vault lock and a turn of the vendor's own do to a running session.

use std::borrow::Cow;
use std::sync::atomic::Ordering;

use fugue_transcript::{
    AssistantMessageContent, AssistantMessageMetadata, Content, Item, Kind, Metadata, Redactor, SubagentContent, SubagentMetadata,
};
use fugue_vendor_contract::{AccountState, Observation, RateLimit, Update, Window};

use super::*;

struct Plain;

impl Redactor for Plain {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

/// A turn the vendor opened by itself is named so.
const VENDOR: &str = "vendor-0197a3b0-0000-7000-8000-000000000001";

fn subagent(session: &str, turn: &str) -> Item {
    Item {
        id: "tool-1".to_owned(),
        session_id: session.to_owned(),
        turn_id: turn.to_owned(),
        kind: Kind::Subagent,
        metadata: Some(Metadata::Subagent(SubagentMetadata {
            status: "running".to_owned(),
            task_id: "task-1".to_owned(),
            tool_name: "Read".to_owned(),
            background: true,
            ..Default::default()
        })),
        content: Some(Content::Subagent(SubagentContent { name: "scout".to_owned(), ..Default::default() })),
        ..Default::default()
    }
}

fn said(session: &str, turn: &str, text: &str) -> Item {
    Item {
        id: "said-1".to_owned(),
        session_id: session.to_owned(),
        turn_id: turn.to_owned(),
        kind: Kind::AssistantMessage,
        metadata: Some(Metadata::AssistantMessage(AssistantMessageMetadata::default())),
        content: Some(Content::AssistantMessage(AssistantMessageContent { text: text.to_owned() })),
        ..Default::default()
    }
}

fn records(item: Item) -> Observation {
    Observation { records: vec![item], ..Default::default() }
}

async fn status(host: &Host, session: &str) -> String {
    let items = host.transcripts.records().transcript(session, 0, 100).await.unwrap();
    items.into_iter().find(|item| item.id == "tool-1").unwrap().metadata.status
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_session_takes_the_update_of_a_subagent_it_left_running() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.report_handle(&session).await;
    host.vendor.emit(records(subagent(&session, "turn-1")));
    host.until(&session, of("TranscriptItemRecorded")).await;
    host.until(&session, |event| event.kind == "TranscriptItemRecorded" && event.metadata.item_id == "tool-1").await;

    let (host, _dead) = host.crashed().await;
    assert_eq!(status(&host, &session).await, "running");
    let target = ops::Target { workspace_id: String::new(), root_name: String::new(), profile: start::Profile::default() };
    host.service.resume_command("resume-1", &session, target).await.unwrap();
    assert_eq!(status(&host, &session).await, "unknown", "the resume settles the lost run");

    // The adapter's own normalizer, seeded with what the host handed it, meets the task again.
    let seeded = host.vendor.specs.lock().unwrap().last().unwrap().subagents.clone();
    let mut normalizer = fugue_claude::Normalizer::new(&session, Arc::new(Plain));
    normalizer.seed_subagents(&seeded);
    let frame = br#"{"type":"system","subtype":"task_started","tool_use_id":"tool-2","task_id":"task-1"}"#;
    let observation = normalizer.normalize(frame).unwrap();
    assert!(!observation.updates.is_empty(), "the normalizer reopens the subagent");
    host.vendor.emit(observation);
    // This vendor's turns must not take the names of the old one's.
    host.vendor.turns.store(1, Ordering::SeqCst);
    host.send("send-2", &session, "go on").await.unwrap();
    host.vendor.emit(completed("turn-2"));
    host.until(&session, |event| event.kind == "VendorTurnEnded" && event.metadata.turn_id == "turn-2").await;
    loop {
        if status(&host, &session).await == "running" {
            break;
        }
        assert_ne!(host.state(&session).await, "closed", "the update ended the session");
        tokio::task::yield_now().await;
    }
    assert_eq!(host.state(&session).await, "ready");
    host.stop().await;
}

// One thread: the actor must have seen the unlock before the turn ends.
#[tokio::test]
async fn an_unlock_before_the_interrupted_turn_ends_leaves_the_session_ready() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.data.vault.lock();
    host.vendor.interrupted.notified().await;
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    run_others().await;
    host.vendor.emit(completed("turn-1"));
    let ended = host.until(&session, of("VendorTurnEnded")).await;
    host.send("send-2", &session, "again").await.unwrap();
    assert!(ended.metadata.state == "waiting" && host.vendor.sent() == ["hello", "again"]);
    host.stop().await;
}

/// A turn of the vendor's own, from its first item to its end.
fn vendor_turn(host: &Host, session: &str, text: &str) {
    host.vendor.emit(records(said(session, VENDOR, text)));
    let next = Item { revision: 1, ..said(session, VENDOR, "and more of it") };
    let update = Update { before: said(session, VENDOR, text), after: next };
    host.vendor.emit(Observation { updates: vec![update], ..Default::default() });
    host.vendor.emit(completed(VENDOR));
}

fn vendor_end(event: &fugue_vendorstore::RecordedEvent) -> bool {
    event.kind == "VendorTurnEnded" && event.metadata.turn_id == VENDOR
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vendor_turn_while_the_vault_is_locked_is_recorded_without_content() {
    let host = Host::start().await;
    let session = host.session().await;
    host.data.vault.lock();
    host.until(&session, |event| event.metadata.state == "waiting").await;
    vendor_turn(&host, &session, "written while locked");
    let ended = host.until(&session, vendor_end).await;
    assert_eq!(ended.metadata.outcome, "completed");
    assert_eq!(host.state(&session).await, "waiting");
    let items = host.transcripts.records().transcript(&session, 0, 100).await.unwrap();
    let item = items.iter().find(|item| item.id == "said-1").unwrap();
    assert!(item.payload_id.is_empty() && item.revision == 2, "stored and updated without content: {item:?}");
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.until(&session, |event| event.sequence > ended.sequence && event.metadata.state == "ready").await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vendor_turn_of_a_session_that_detached_is_recorded() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.interrupt_fails.store(true, Ordering::SeqCst);
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    host.until(&session, |event| event.metadata.state == "detached").await;
    vendor_turn(&host, &session, "still talking");
    assert_eq!(host.until(&session, vendor_end).await.metadata.outcome, "completed");
    assert_eq!(host.state(&session).await, "detached");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_session_sees_of_its_account_reaches_the_registry() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let window = Window { name: "five_hour".to_owned(), utilization: 0.5, ..Window::default() };
    let quota = RateLimit { windows: vec![window], complete: false };
    host.vendor.emit(Observation { quota: Some(quota), ..Default::default() });
    host.vendor.emit(Observation { auth_failed: true, ..Default::default() });
    // Handled after the two, and seen in the journal.
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    let account = host.accounts.account("claude", "").unwrap();
    assert_eq!(account.windows.first().map(|window| window.name.as_str()), Some("five_hour"));
    assert_eq!(account.state, AccountState::NeedsLogin);
    host.stop().await;
}
