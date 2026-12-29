//! What a read may show: a stored value in no kind of item, an image only where a message shows
//! one, and each committed item told to the observer.

use std::sync::{Mutex, Weak};

use fugue_transcript::{Content, Item as TranscriptItem, Metadata};

use super::*;
use crate::services::transcript::Committed;

/// The text of every field: the words that must stay and the value that must not.
const SAID: &str = "the value is plum-orchard-seven";

/// Stores one item as the write path leaves it: nothing masked.
async fn stored(host: &Host, at: i64, id: &str, kind: Kind, task: &str, json: &str) -> i64 {
    let content = content::decode(kind, json.as_bytes()).unwrap().unwrap();
    let mut metadata = ItemMetadata { task_id: task.to_owned(), ..ItemMetadata::default() };
    match kind {
        Kind::ToolCall => (metadata.tool, metadata.status) = ("Bash".to_owned(), "succeeded".to_owned()),
        Kind::Subagent => metadata.status = "succeeded".to_owned(),
        Kind::FileChange => metadata.change_kind = "modify".to_owned(),
        _ => {}
    }
    let item = Item {
        id: id.to_owned(),
        turn_id: "t".to_owned(),
        kind: kind.as_str().to_owned(),
        content: Some(Secret::new(encode(&content).into_bytes())),
        metadata,
        ..Item::default()
    };
    let event = StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") };
    host.service.store.append("s", at, event).await.unwrap()
}

#[tokio::test]
async fn a_stored_value_is_in_no_read_of_any_kind_of_item() {
    let host = Host::start_with(Some(STORED), None).await;
    let diff = format!("@@ -1 +1 @@\n-old\n+{SAID}\n");
    let items = [
        ("ask", Kind::UserMessage, "", serde_json::json!({ "Text": SAID, "Attachments": [SAID] })),
        ("think", Kind::Reasoning, "", serde_json::json!({ "Text": SAID })),
        ("call", Kind::ToolCall, "", serde_json::json!({ "Title": SAID, "Input": SAID, "Output": SAID })),
        ("run", Kind::Subagent, "task-7", serde_json::json!({ "Name": SAID, "Description": SAID, "Result": SAID, "Prompt": SAID })),
        ("child", Kind::FileChange, "task-7", serde_json::json!({ "Path": SAID, "OldPath": SAID, "Diff": diff })),
        ("say", Kind::AssistantMessage, "", serde_json::json!({ "Text": SAID })),
    ];
    let mut at = host.turn().await;
    for (id, kind, task, json) in &items {
        at = stored(&host, at, id, *kind, task, &json.to_string()).await;
    }
    for (id, ..) in &items {
        let item = host.service.item("s", id).await.unwrap();
        let json = String::from_utf8(item.item.content_json.clone()).unwrap();
        assert!(json.contains("the value is ") && !json.contains(STORED), "{id}: {json}");
        assert!(!holds(&item, STORED), "{id}");
        match host.service.item_detail("s", id, true).await {
            Ok(detail) => assert!(!detail.content_locked && !holds(&detail, STORED), "{id}"),
            // A run opens as its own rows, not as a detail.
            Err(err) => assert_eq!((*id, err.code()), ("run", Code::TranscriptItemNotOpenable)),
        }
    }
    let rows = host.service.rows(&rows_request()).await.unwrap();
    assert!(holds(&rows, "the value is ") && !holds(&rows, STORED));
    let inside = pb::TranscriptSubagentRowsRequest { session_id: "s".to_owned(), subagent_item_id: "run".to_owned(), ..Default::default() };
    assert!(!holds(&host.service.subagent_rows(&inside).await.unwrap(), STORED));
    assert!(!holds(&host.service.subagents("s", 0).await.unwrap(), STORED));
    assert!(!holds(&host.service.page("s", 0, 0).await.unwrap(), STORED));
    let (snapshot, _) = host.service.clone().snapshot_of("s").await;
    assert!(!snapshot.content_locked && !holds(&snapshot, STORED));
    assert!(holds(&host.service.subagents("s", 0).await.unwrap(), "the value is "));
    assert!(holds(&host.service.subagent_rows(&inside).await.unwrap(), "the value is "));

    // Locked already, not while the read runs: a run and what it holds say no word either.
    host.vault.lock();
    let runs = host.service.subagents("s", 0).await.unwrap();
    assert!(!runs.runs.is_empty() && !holds(&runs, "the value is "), "{runs:?}");
    let within = host.service.subagent_rows(&inside).await.unwrap();
    assert!(!within.rows.is_empty() && !holds(&within, "the value is "), "{within:?}");
    for (before, limit) in [(0, 2), (at, 2)] {
        let paged = pb::TranscriptRowsRequest { before_sequence: before, limit, ..rows_request() };
        let page = host.service.rows(&paged).await.unwrap();
        assert!(!page.items.is_empty() && !holds(&page, "the value is "), "{before} {limit}");
    }
    host.stop().await;
}

/// The addresses are of the `invalid` domain, which no resolver answers: the one that is shown
/// gets as far as the fetch and no request leaves the machine.
#[tokio::test]
async fn an_image_is_fetched_only_where_a_reply_shows_it_over_https() {
    let host = Host::start().await;
    let at = host.turn().await;
    let asked = r#"{"Text":"![mine](https://user.invalid/u.png)"}"#;
    let at = host.item(at, "ask", Kind::UserMessage, asked).await;
    let said = r#"{"Text":"![a](https://shown.invalid/a.png) ![p](http://plain.invalid/p.png)"}"#;
    host.item(at, "say", Kind::AssistantMessage, said).await;
    host.service.rows(&rows_request()).await.unwrap();
    let asked = async |src: &str| host.service.remote_image("s", src).await.map(drop).unwrap_err().code();
    for refused in ["https://other.invalid/b.png", "http://plain.invalid/p.png", "https://user.invalid/u.png"] {
        assert_eq!(asked(refused).await, Code::ImageRemoteNotInSession, "{refused}");
    }
    assert_ne!(asked("https://shown.invalid/a.png").await, Code::ImageRemoteNotInSession);
    host.stop().await;
}

#[derive(Default)]
struct Seen(Mutex<Vec<(String, String)>>);

impl Committed for Seen {
    fn committed(&self, session: &str, item: &TranscriptItem) {
        self.0.lock().unwrap().push((session.to_owned(), item.id.clone()));
    }
}

#[tokio::test]
async fn every_item_of_a_group_commit_is_told_to_the_observer() {
    let host = Host::start().await;
    let at = host.turn().await;
    let seen = Arc::new(Seen::default());
    let observer: Arc<dyn Committed> = seen.clone();
    let weak: Weak<dyn Committed> = Arc::downgrade(&observer);
    host.service.on_commit(weak);
    let prepared = ["first", "second"].map(|id| {
        let content = fugue_transcript::AssistantMessageContent { text: id.to_owned() };
        let item = TranscriptItem {
            id: id.to_owned(),
            session_id: "s".to_owned(),
            turn_id: "t".to_owned(),
            kind: Kind::AssistantMessage,
            content: Some(Content::AssistantMessage(content)),
            metadata: Some(Metadata::AssistantMessage(Default::default())),
            ..Default::default()
        };
        host.service.prepare_record(item, b"{}").ok().unwrap()
    });
    assert!(host.service.store_prepared("s", at, prepared.into()).await.is_ok());
    let told = |id: &str| ("s".to_owned(), id.to_owned());
    assert_eq!(*seen.0.lock().unwrap(), [told("first"), told("second")]);
    host.stop().await;
}
