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

/// The names of the host's topics. A module that follows one reads its payloads in its own wrapper; the
/// router only needs the name. Only the first two are read today.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_id_topics_are_a_prefix_and_the_id() {
        assert_eq!(transcript_topic("s1"), "transcript:s1");
        assert_eq!(transcript_delta_topic("s1"), "transcript-delta:s1");
        assert_eq!(team_topic("t9"), "team:t9");
    }

    #[test]
    fn a_session_event_moves_the_list_unless_it_is_an_activity_tick() {
        use crate::pb::host::{HostEvent, SnapshotEvent};
        let event =
            |kind: &str| SubscribeResponse { kind: Some(Kind::Event(HostEvent { sequence: 1, r#type: kind.into(), payload: Vec::new() })) };
        assert!(session_list_moved(&event("vendor_session.state")));
        assert!(!session_list_moved(&event(EVENT_ACTIVITY)));
        assert!(session_list_moved(&SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent::default())) }));
    }
}
