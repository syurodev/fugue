//! A protected value that changes: what was masked before it is not sent after.

use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use crate::events::{Cursor, Subscription};

use super::*;

const VALUE: &str = "swordfish";

/// Masks the value once it is protected, which raises the generation.
#[derive(Default)]
struct Changing {
    generation: AtomicU64,
    protected: AtomicBool,
    /// The next masking still uses the old values and they change right after it.
    during: AtomicBool,
    seen: Mutex<usize>,
}

impl Changing {
    fn change(&self) {
        self.protected.store(true, Ordering::Release);
        self.generation.fetch_add(1, Ordering::Release);
    }
}

impl Redactor for Changing {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        *self.seen.lock().unwrap() += 1;
        let masked = if self.protected.load(Ordering::Acquire) && text.contains(VALUE) {
            Cow::Owned(text.replace(VALUE, "[redacted]"))
        } else {
            Cow::Borrowed(text)
        };
        if self.during.swap(false, Ordering::AcqRel) {
            self.change();
        }
        masked
    }
}

impl Masker for Changing {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
}

async fn start() -> (Host, Arc<Changing>) {
    let mask = Arc::new(Changing::default());
    let host = Host::start_with(None, Some(Arc::clone(&mask) as Arc<dyn Masker>)).await;
    (host, mask)
}

fn say(host: &Host, item: &str, text: &str) {
    host.service.stream_item("s", item, 0, ViewKind::Text, Kind::AssistantMessage, text);
}

async fn delta(of: &mut Subscription) -> pb::TranscriptDelta {
    decode_message::<pb::TranscriptDelta>(&of.next().await.unwrap().payload).unwrap()
}

async fn snapshot_of(host: &Host) -> pb::TranscriptDeltaSnapshot {
    let mut late = host.service.hub.subscribe("transcript-delta:s", None).await.unwrap();
    let (state, _) = late.take_snapshot().unwrap();
    decode_message::<pb::TranscriptDeltaSnapshot>(&state).unwrap()
}

#[tokio::test]
async fn text_streamed_before_a_value_was_protected_is_not_sent_after() {
    let (host, mask) = start().await;
    let hub = Arc::clone(&host.service.hub);
    let mut reader = hub.subscribe("transcript-delta:s", None).await.unwrap();
    // Reads nothing until the value changed.
    let mut queued = hub.subscribe("transcript-delta:s", None).await.unwrap();
    say(&host, "said", "say swordfish");
    let first = reader.next().await.unwrap();
    assert!(holds(&decode_message::<pb::TranscriptDelta>(&first.payload).unwrap(), VALUE));
    assert!(holds(&host.service.rows(&rows_request()).await.unwrap(), VALUE), "the live item is a row");
    assert!(holds(&snapshot_of(&host).await, VALUE));

    mask.change();
    assert!(!holds(&snapshot_of(&host).await, VALUE));
    assert!(!holds(&host.service.rows(&rows_request()).await.unwrap(), VALUE));
    // From before the first delta: what the catch-up ring holds.
    let cursor = Cursor { topic: "transcript-delta:s", incarnation: hub.incarnation(), sequence: first.seq - 1 };
    let mut resumed = hub.subscribe("transcript-delta:s", Some(cursor)).await.unwrap();
    say(&host, "other", "more");
    for subscription in [&mut queued, &mut resumed] {
        assert_eq!(delta(subscription).await.item_id, "other");
    }
    // The item is masked again as soon as it grows.
    say(&host, "said", "say swordfish again");
    assert_eq!(delta(&mut queued).await.view.text, "say [redacted] again");
    assert!(holds(&snapshot_of(&host).await, "[redacted]"));
    host.stop().await;
}

#[tokio::test]
async fn a_view_masked_while_a_value_changed_is_not_sent() {
    let (host, mask) = start().await;
    let hub = Arc::clone(&host.service.hub);
    let mut queued = hub.subscribe("transcript-delta:s", None).await.unwrap();
    mask.during.store(true, Ordering::Release);
    say(&host, "said", "say swordfish");
    say(&host, "other", "more");
    assert_eq!(delta(&mut queued).await.item_id, "other");
    assert!(!holds(&snapshot_of(&host).await, VALUE));
    host.stop().await;
}

#[tokio::test]
async fn a_queued_item_event_loses_a_view_masked_before_a_value_changed() {
    let (host, mask) = start().await;
    let hub = Arc::clone(&host.service.hub);
    let mut durable = hub.subscribe("transcript:s", None).await.unwrap();
    let at = host.turn().await;
    host.service.publish_committed("s", at).await.unwrap();
    assert_eq!(durable.next().await.unwrap().kind, topics::STATE_EVENT);
    let content = fugue_transcript::AssistantMessageContent { text: "say swordfish".to_owned() };
    let item = fugue_transcript::Item {
        id: "kept".to_owned(),
        session_id: "s".to_owned(),
        turn_id: "t".to_owned(),
        kind: Kind::AssistantMessage,
        content: Some(fugue_transcript::Content::AssistantMessage(content)),
        metadata: Some(fugue_transcript::Metadata::AssistantMessage(Default::default())),
        ..Default::default()
    };
    host.service.record_item("s", at, &item, b"{}").await.unwrap();
    mask.change();
    let event = decode_message::<pb::TranscriptItemEvent>(&durable.next().await.unwrap().payload).unwrap();
    assert_eq!(event.item_id, "kept");
    assert!(!event.view.is_set());
    host.stop().await;
}

/// What a subagent was told to do stands in the item's sealed content: it survives the store, and
/// every read masks it.
#[tokio::test]
async fn a_subagents_prompt_is_stored_sealed_and_read_masked() {
    const PROMPT: &str = "type hunter2, then wait";
    let host = Host::start().await;
    let at = host.turn().await;
    let item = |id: &str, prompt: String| fugue_transcript::Item {
        id: id.to_owned(),
        session_id: "s".to_owned(),
        turn_id: "t".to_owned(),
        kind: Kind::Subagent,
        content: Some(fugue_transcript::Content::Subagent(fugue_transcript::SubagentContent {
            name: "Agent".to_owned(),
            description: "slow job".to_owned(),
            prompt,
            ..Default::default()
        })),
        metadata: Some(fugue_transcript::Metadata::Subagent(fugue_transcript::SubagentMetadata {
            status: "running".to_owned(),
            task_id: id.to_owned(),
            ..Default::default()
        })),
        ..Default::default()
    };
    host.service.record_item("s", at, &item("run", PROMPT.to_owned()), b"{}").await.unwrap();
    for file in fs::read_dir(&host.dir).unwrap() {
        let path = file.unwrap().path();
        if path.is_file() {
            let bytes = fs::read(&path).unwrap();
            assert!(!bytes.windows(9).any(|window| window == b"then wait"), "{} holds the prompt", path.display());
        }
    }
    let stored = host.service.store.stored_item("s", "run").await.unwrap();
    let plain = host.service.store.open_payload("s", &stored.payload_id).await.unwrap();
    assert!(String::from_utf8_lossy(plain.reveal()).contains(PROMPT), "the prompt is not kept as written");

    let runs = host.service.subagents("s", 0).await.unwrap();
    let whole = host.service.item("s", "run").await.unwrap();
    let inside = pb::TranscriptSubagentRowsRequest { session_id: "s".to_owned(), subagent_item_id: "run".to_owned(), ..Default::default() };
    let inside = host.service.subagent_rows(&inside).await.unwrap();
    assert!(holds(&runs, "type [redacted], then wait") && !holds(&runs, "hunter2"));
    assert!(holds(&whole, "type [redacted], then wait") && !holds(&whole, "hunter2"));
    assert!(holds(&inside, "type [redacted], then wait") && !holds(&inside, "hunter2"));

    // Too long for one payload: it is cut like any other long field.
    let at = host.service.store.snapshot("s").await.unwrap().last_sequence;
    let long = "p".repeat(fugue_vault::sealing::MAX_PAYLOAD_PLAINTEXT_BYTES + 1);
    host.service.record_item("s", at, &item("long", long), b"{}").await.unwrap();
    assert!(host.service.store.stored_item("s", "long").await.unwrap().metadata.content_truncated);
    host.stop().await;
}

/// A decision a subagent's request got late stands in an older turn: what streams is still of the
/// turn that started last, and the older one keeps its footer (FUG-665).
#[tokio::test]
async fn what_streams_is_not_of_the_turn_a_late_decision_stands_in() {
    let host = Host::start().await;
    let mut at = host.turn().await;
    let started = StoreEvent { turn_id: "u".to_owned(), ..StoreEvent::new("VendorTurnStarted") };
    let said = ItemMetadata { model: "model-1".to_owned(), ..ItemMetadata::default() };
    let items = [("said", "t", "assistant_message", said), ("asked", "u", "user_message", ItemMetadata::default())];
    let late = ("decided", "t", "approval", ItemMetadata { decision: "allow".to_owned(), ..ItemMetadata::default() });
    for (id, turn, kind, metadata) in items.into_iter().chain([late]) {
        if id == "asked" {
            at = host.service.store.append("s", at, started.clone()).await.unwrap();
        }
        let item = Item { id: id.to_owned(), turn_id: turn.to_owned(), kind: kind.to_owned(), metadata, ..Item::default() };
        let event = StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") };
        at = host.service.store.append("s", at, event).await.unwrap();
    }
    // A publisher shows the text from a task of its own: its delta says the row is there.
    let mut deltas = host.service.hub.subscribe("transcript-delta:s", None).await.unwrap();
    host.service.stream_item("s", "draft", 0, ViewKind::Text, Kind::AssistantMessage, "a draft");
    deltas.next().await.unwrap();
    let rows = host.service.rows(&rows_request()).await.unwrap();
    assert!(holds(&rows, "a draft"), "the live item is not a row");
    assert!(holds(&rows, "model-1"), "the older turn lost its footer");
    // A window that holds nothing of the decision's turn but the decision.
    let item = |turn: &str, kind| RowItem { turn_id: turn.to_owned(), kind, ..RowItem::default() };
    let window = [item("u", Kind::UserMessage), item("t", Kind::Approval)];
    let live = host.service.live_items("s", &["draft".to_owned()].into(), &window);
    assert_eq!(live.iter().map(|item| item.turn_id.as_str()).collect::<Vec<_>>(), ["u"]);
    host.stop().await;
}

#[test]
fn a_protected_value_in_a_sent_path_is_masked() {
    let stored =
        format!(r#"{{"Text":"","Attachments":["a"],"Files":[{{"Name":"a","Type":"","Size":0,"Pieces":null,"Path":"/w/{VALUE}/a"}}]}}"#);
    let mut content = content::decode(Kind::UserMessage, stored.as_bytes()).unwrap().unwrap();
    let redactor = Changing::default();
    redactor.change();
    content::redact(&mut content, &redactor);
    let fugue_transcript::Content::UserMessage(message) = content else { panic!("a user message") };
    assert!(!message.files[0].path.contains(VALUE) && message.files[0].path.ends_with("/a"));
}
