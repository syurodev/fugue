//! The context panel's Compact: offered only for a live session whose vendor lists the command, refused on the press
//! when the state changed, and sent as the vendor's own `/compact`, once.

use fugue_platform::errcode::Code;
use fugue_transcript::{AssistantMessageContent, AssistantMessageMetadata, Content, Item, Kind, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::{Observation, SlashCommand};

use super::composer::Check;
use super::*;

async fn offer(host: &Host, session: &str) -> Option<String> {
    let state = host.service.composer_state(&Check::default(), session, None).await.unwrap();
    state.compaction.as_option().map(|c| c.disabled_reason.clone())
}

async fn press(host: &Host, command: &str, session: &str) -> Result<(), failure::Failed> {
    let message = ops::Message { session_id: session.to_owned(), text: "/compact".to_owned(), attachments: Vec::new() };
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
    let message = ops::Message { session_id: session.clone(), text: "/compact now".to_owned(), attachments: Vec::new() };
    let refused = host.service.compact_command("c-1", message).await.unwrap_err();
    assert_eq!(refused.code, Code::InvalidArgument);
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}
