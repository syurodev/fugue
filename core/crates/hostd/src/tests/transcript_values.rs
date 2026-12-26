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
