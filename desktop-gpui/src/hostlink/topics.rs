//! Reading the topics the app follows: `vendor-sessions` (any journaled change means the list moved) and
//! `transcript:<session>` (the snapshot of open items, then item upserts). Payloads of the transcript
//! topic are protobuf; the session topic's JSON payload is not read at all, the list is read again.

use prost::Message;

use super::model::{Entry, Live};
use super::pb::host::subscribe_response::Kind;
use super::pb::host::SubscribeResponse;
use super::pb::transcript::{TranscriptItemEvent, TranscriptSnapshot};

pub const TOPIC_VENDOR_SESSIONS: &str = "vendor-sessions";
const TOPIC_TRANSCRIPT: &str = "transcript:";
const EVENT_ACTIVITY: &str = "vendor_session.activity";
const EVENT_TRANSCRIPT_ITEM: &str = "transcript.item";

pub fn transcript_topic(session_id: &str) -> String {
    format!("{TOPIC_TRANSCRIPT}{session_id}")
}

/// A session-list message that moves the list. Activity ticks are not journaled and arrive often; the
/// sidebar does not show them, so they do not cost a read.
pub fn session_list_moved(message: &SubscribeResponse) -> bool {
    match &message.kind {
        Some(Kind::Event(event)) => event.r#type != EVENT_ACTIVITY,
        Some(Kind::Snapshot(_)) => true,
        Some(Kind::End(_)) | None => false,
    }
}

/// A transcript-topic message as a change to show; `None` for anything the read-only view ignores
/// (turn states, deltas) or cannot decode.
pub fn transcript_change(message: SubscribeResponse) -> Option<Live> {
    match message.kind? {
        Kind::Snapshot(snapshot) => {
            let decoded = TranscriptSnapshot::decode(snapshot.state.as_slice()).ok()?;
            let locked = decoded.content_locked;
            let entries = decoded.items.into_iter().map(|item| Entry::from_durable(item, locked)).collect();
            Some(Live::Snapshot { entries, content_locked: locked })
        }
        Kind::Event(event) if event.r#type == EVENT_TRANSCRIPT_ITEM => {
            TranscriptItemEvent::decode(event.payload.as_slice()).ok().map(|item| Live::Item(Box::new(Entry::from_event(item))))
        }
        Kind::Event(_) | Kind::End(_) => None,
    }
}
