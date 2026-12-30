//! The context panel's Compact: offered only for a live session whose vendor lists the command, refused on the press
//! when the state changed, and sent as the vendor's own `/compact`, once.

use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_transcript::{AssistantMessageContent, AssistantMessageMetadata, Content, Item, Kind, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::{Attachment, Observation, SlashCommand};

use super::composer::Check;
use super::live::Command;
use super::*;

async fn offer(host: &Host, session: &str) -> Option<String> {
    let state = host.service.composer_state(&Check::default(), session, None).await.unwrap();
    state.compaction.as_option().map(|c| c.disabled_reason.clone())
}

async fn press(host: &Host, command: &str, session: &str) -> Result<(), failure::Failed> {
    let message = ops::Message { session_id: session.to_owned(), text: "/compact".to_owned(), attachments: Vec::new(), files: Vec::new() };
    host.service.compact_command(command, message).await
}

fn lists_compact(host: &Host) {
    *host.vendor.commands.lock().unwrap() = vec![SlashCommand { name: "compact".to_owned(), description: String::new() }];
}

fn item(session: &str, turn: &str, id: &str, kind: Kind, metadata: Metadata, content: Content) -> Observation {
    let item = Item {
        id: id.to_owned(),
        session_id: session.to_owned(),
        turn_id: turn.to_owned(),
        kind,
        metadata: Some(metadata),
        content: Some(content),
        ..Item::default()
    };
    Observation { records: vec![item], ..Default::default() }
}

fn reply(session: &str, turn: &str) -> Observation {
    let content = Content::AssistantMessage(AssistantMessageContent { text: "answer".to_owned() });
    item(session, turn, "said", Kind::AssistantMessage, Metadata::AssistantMessage(AssistantMessageMetadata::default()), content)
}

fn compacted(session: &str, turn: &str) -> Observation {
    let metadata = NoticeMetadata { level: "info".to_owned(), code: "compacted".to_owned(), ..Default::default() };
    let content = Content::Notice(NoticeContent { text: "Context compacted".to_owned(), ..Default::default() });
    item(session, turn, "compacted", Kind::Notice, Metadata::Notice(metadata), content)
}

async fn end(host: &Host, session: &str, turn: &'static str) {
    host.vendor.emit(completed(turn));
    host.until(session, |event| event.kind == "VendorTurnEnded" && event.metadata.turn_id == turn).await;
}

/// A ready session that lists `compact` and holds one answered turn.
async fn answered() -> (Host, String) {
    let host = Host::start().await;
    lists_compact(&host);
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(reply(&session, "turn-1"));
    end(&host, &session, "turn-1").await;
    (host, session)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vendor_without_the_command_has_no_compact() {
    let host = Host::start().await;
    let session = host.session().await;
    assert_eq!(offer(&host, &session).await, None);
    assert_eq!(press(&host, "c-1", &session).await.unwrap_err().code, Code::VendorSessionState);
    assert!(host.vendor.sent().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_press_sends_the_vendors_command_once_and_then_nothing_is_left_to_compact() {
    let (host, session) = answered().await;
    assert_eq!(offer(&host, &session).await.as_deref(), Some(""));
    press(&host, "c-1", &session).await.unwrap();
    press(&host, "c-1", &session).await.unwrap();
    assert_eq!(host.vendor.sent(), ["hello", "/compact"]);
    // A second window's press while the compaction's turn runs.
    assert_eq!(offer(&host, &session).await.as_deref(), Some("Wait for the turn to finish."));
    assert_eq!(press(&host, "c-2", &session).await.unwrap_err().code, Code::VendorSessionState);
    let activity = fugue_vendor_contract::Activity { name: "compacting".to_owned(), ..Default::default() };
    host.vendor.emit(Observation { activity: Some(activity), ..compacted(&session, "turn-2") });
    // The activity of an observation is taken before its records.
    host.until(&session, |event| event.metadata.item_id == "compacted").await;
    assert_eq!(offer(&host, &session).await.as_deref(), Some("A compaction is running."));
    end(&host, &session, "turn-2").await;
    assert_eq!(offer(&host, &session).await.as_deref(), Some("There is nothing to compact yet."));
    assert_eq!(press(&host, "c-3", &session).await.unwrap_err().code, Code::VendorSessionState);
    assert_eq!(host.vendor.sent(), ["hello", "/compact"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_with_no_answer_yet_has_nothing_to_compact() {
    let host = Host::start().await;
    lists_compact(&host);
    let session = host.session().await;
    assert_eq!(offer(&host, &session).await.as_deref(), Some("There is nothing to compact yet."));
    assert_eq!(press(&host, "c-1", &session).await.unwrap_err().code, Code::VendorSessionState);
    assert!(host.vendor.sent().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_press_never_resumes_a_stopped_session_as_a_typed_command_does() {
    let (host, session) = answered().await;
    host.report_handle(&session).await;
    host.service.close_command("close-1", &session).await.unwrap();
    assert_eq!(offer(&host, &session).await, None);
    assert_eq!(press(&host, "c-1", &session).await.unwrap_err().code, Code::VendorSessionState);
    assert_eq!(host.vendor.specs.lock().unwrap().len(), 1, "nothing was started");
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_command_alone_is_a_compaction() {
    let (host, session) = answered().await;
    let message = ops::Message { session_id: session.clone(), text: "/compact now".to_owned(), attachments: Vec::new(), files: Vec::new() };
    let refused = host.service.compact_command("c-1", message).await.unwrap_err();
    assert_eq!(refused.code, Code::InvalidArgument);
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}

fn said(session: &str, turn: &str, id: &str, model_id: &str, task_id: &str) -> Observation {
    let content = Content::AssistantMessage(AssistantMessageContent { text: "answer".to_owned() });
    let metadata = AssistantMessageMetadata { model_id: model_id.to_owned(), task_id: task_id.to_owned(), cut_off: false };
    item(session, turn, id, Kind::AssistantMessage, Metadata::AssistantMessage(metadata), content)
}

const OWN: &str = "vendor-0197a3b0-0000-7000-8000-000000000001";

/// A ready session in which the vendor has begun a turn of its own.
async fn in_a_vendor_turn() -> (Host, String) {
    let (host, session) = answered().await;
    host.vendor.emit(said(&session, OWN, "own", "claude-x", ""));
    host.until(&session, |event| event.metadata.item_id == "own").await;
    assert_eq!(host.state(&session).await, "ready");
    (host, session)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_of_the_vendors_own_holds_compact_back_until_it_ends() {
    let (host, session) = in_a_vendor_turn().await;
    assert_eq!(offer(&host, &session).await.as_deref(), Some("Wait for the turn to finish."));
    assert_eq!(press(&host, "c-1", &session).await.unwrap_err().code, Code::VendorSessionState);
    assert_eq!(host.vendor.sent(), ["hello"]);
    end(&host, &session, OWN).await;
    assert_eq!(offer(&host, &session).await.as_deref(), Some(""));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_the_vendor_runs_itself_holds_compact_back_in_any_state() {
    let (host, session) = answered().await;
    let activity = fugue_vendor_contract::Activity { name: "compacting".to_owned(), ..Default::default() };
    host.vendor.emit(Observation { activity: Some(activity), ..said(&session, "turn-1", "mid", "claude-x", "") });
    host.until(&session, |event| event.metadata.item_id == "mid").await;
    assert_eq!(host.state(&session).await, "ready");
    assert_eq!(offer(&host, &session).await.as_deref(), Some("A compaction is running."));
    assert_eq!(press(&host, "c-1", &session).await.unwrap_err().code, Code::VendorSessionState);
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_actor_refuses_a_compact_that_meets_an_open_turn() {
    let (host, session) = in_a_vendor_turn().await;
    let message = ops::Message { session_id: session.clone(), text: "/compact".to_owned(), attachments: Vec::new(), files: Vec::new() };
    let ops::Prepared { input, sent, claim, .. } = ops::prepare("send", "c-1", message).unwrap();
    let live = host.service.live(&session).unwrap();
    let asked = live.call(|reply| Command::Send { input, sent, claim, compaction: true, reply }).await.unwrap();
    assert_eq!(asked.unwrap_err().code, Code::VendorSessionState);
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_of_the_cli_and_a_subagents_work_are_nothing_to_compact_and_a_reset_is_an_end() {
    let host = Host::start().await;
    lists_compact(&host);
    let session = host.session().await;
    host.send("send-1", &session, "/compact").await.unwrap();
    host.vendor.emit(said(&session, "turn-1", "refusal", "<synthetic>", ""));
    host.vendor.emit(said(&session, "turn-1", "nested", "claude-x", "task-1"));
    end(&host, &session, "turn-1").await;
    assert_eq!(offer(&host, &session).await.as_deref(), Some("There is nothing to compact yet."));
    host.send("send-2", &session, "hello").await.unwrap();
    host.vendor.emit(said(&session, "turn-2", "real", "claude-x", ""));
    end(&host, &session, "turn-2").await;
    assert_eq!(offer(&host, &session).await.as_deref(), Some(""));
    host.send("send-3", &session, "/clear").await.unwrap();
    let metadata = NoticeMetadata { level: "info".to_owned(), code: "conversation_reset".to_owned(), ..Default::default() };
    let content = Content::Notice(NoticeContent { text: "Conversation reset".to_owned(), ..Default::default() });
    host.vendor.emit(item(&session, "turn-3", "reset", Kind::Notice, Metadata::Notice(metadata), content));
    end(&host, &session, "turn-3").await;
    assert_eq!(offer(&host, &session).await.as_deref(), Some("There is nothing to compact yet."));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_takes_no_attachment() {
    let (host, session) = answered().await;
    let file = Attachment {
        name: "a.txt".to_owned(),
        media_type: "text/plain".to_owned(),
        data: std::sync::Arc::new(b"x".to_vec()),
        note: String::new(),
    };
    let message = ops::Message { session_id: session.clone(), text: "/compact".to_owned(), attachments: vec![file], files: Vec::new() };
    assert_eq!(host.service.compact_command("c-1", message).await.unwrap_err().code, Code::InvalidArgument);
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_vault_is_the_reason_it_cannot_be_pressed() {
    let (host, session) = answered().await;
    host.data.vault.lock();
    assert_eq!(offer(&host, &session).await.as_deref(), Some("The vault is locked. Unlock it to continue."));
    host.stop().await;
}

/// What the composer reads the session again for: the next activity of it that the topic carries, if one comes.
async fn told(topic: &mut crate::events::Subscription, session: &str, limit: Duration) -> bool {
    let next = async {
        loop {
            let Some(event) = topic.next().await else { return false };
            if event.kind == "vendor_session.activity" && String::from_utf8_lossy(&event.payload).contains(session) {
                return true;
            }
        }
    };
    tokio::time::timeout(limit, next).await.unwrap_or(false)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_of_the_vendors_own_tells_the_subscribers_at_its_start_and_at_its_end() {
    let (host, session) = answered().await;
    let mut topic = host.hub.subscribe("vendor-sessions", None).await.unwrap();
    let (long, short) = (Duration::from_secs(30), Duration::from_millis(300));
    host.vendor.emit(said(&session, OWN, "own", "claude-x", ""));
    assert!(told(&mut topic, &session, long).await, "its start");
    host.vendor.emit(said(&session, OWN, "more", "claude-x", ""));
    host.until(&session, |event| event.metadata.item_id == "more").await;
    assert!(!told(&mut topic, &session, short).await, "only a change is told");
    end(&host, &session, OWN).await;
    assert!(told(&mut topic, &session, long).await, "its end");
    assert!(!told(&mut topic, &session, short).await, "once");
    assert_eq!(offer(&host, &session).await.as_deref(), Some(""));
    host.stop().await;
}
