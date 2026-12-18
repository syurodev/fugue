//! Reading the topics the app follows: the names of the session topics (`vendor-sessions`, `interaction`, `workspaces`) and
//! `transcript:<session>` (the snapshot of open items, then item upserts). Payloads of the transcript
//! topic are protobuf; the session topic's JSON payload is not read at all, the list is read again.

use prost::Message;

use super::model::{Entry, Live};
use super::pb::host::subscribe_response::Kind;
use super::pb::host::SubscribeResponse;
use super::pb::transcript::{TranscriptItemEvent, TranscriptSnapshot};
use super::rows::MAX_SNAPSHOT_ITEMS;

pub const TOPIC_VENDOR_SESSIONS: &str = "vendor-sessions";
const TOPIC_TRANSCRIPT: &str = "transcript:";
const EVENT_TRANSCRIPT_ITEM: &str = "transcript.item";
const EVENT_TRANSCRIPT_STATE: &str = "transcript.state";

/// The names of the host's topics. A module that follows one reads its payloads in its own wrapper; the
/// router only needs the name. Only the transcript topic is read here; the tree topics are signals (see `session_tree_link.rs`).
pub const TOPIC_INTERACTION: &str = "interaction";
pub const TOPIC_QUOTA: &str = "quota";
pub const TOPIC_LOGIN: &str = "login";
pub const TOPIC_VAULT: &str = "vault";
pub const TOPIC_WORKSPACES: &str = "workspaces";
const TOPIC_TRANSCRIPT_DELTA: &str = "transcript-delta:";
const TOPIC_TEAM: &str = "team:";

pub fn transcript_topic(session_id: &str) -> String {
    format!("{TOPIC_TRANSCRIPT}{session_id}")
}

/// The coalesced streaming text of a session's open items.
pub fn transcript_delta_topic(session_id: &str) -> String {
    format!("{TOPIC_TRANSCRIPT_DELTA}{session_id}")
}

pub fn team_topic(team_id: &str) -> String {
    format!("{TOPIC_TEAM}{team_id}")
}

/// A transcript-topic message as a change to show; `None` for anything the read-only view ignores
/// (deltas) or cannot decode.
pub fn transcript_change(message: SubscribeResponse) -> Option<Live> {
    match message.kind? {
        Kind::Snapshot(snapshot) => {
            let decoded = TranscriptSnapshot::decode(snapshot.state.as_slice()).ok()?;
            let locked = decoded.content_locked;
            let skip = decoded.items.len().saturating_sub(MAX_SNAPSHOT_ITEMS);
            let entries = decoded.items.into_iter().skip(skip).map(|item| Entry::from_durable(item, locked)).collect();
            Some(Live::Snapshot { entries, content_locked: locked })
        }
        Kind::Event(event) if event.r#type == EVENT_TRANSCRIPT_ITEM => {
            TranscriptItemEvent::decode(event.payload.as_slice()).ok().map(|item| Live::Item(Box::new(Entry::from_event(item))))
        }
        Kind::Event(event) if event.r#type == EVENT_TRANSCRIPT_STATE => Some(Live::State),
        Kind::Event(_) | Kind::End(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_id_topics_are_a_prefix_and_the_id() {
        assert_eq!(transcript_topic("s1"), "transcript:s1");
        assert_eq!(transcript_delta_topic("s1"), "transcript-delta:s1");
        assert_eq!(team_topic("t9"), "team:t9");
    }
}
