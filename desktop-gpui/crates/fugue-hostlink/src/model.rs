//! What the UI receives from the hostlink: plain values, so the views never touch the wire types except
//! through `Entry`, the one shape every transcript source (page, snapshot, item event) maps onto.

use super::pb::transcript::{
    TranscriptDurableItem, TranscriptEntry, TranscriptItemEvent, TranscriptKind, TranscriptMetadata, TranscriptView,
};
use super::rows::clipped_view;

/// One transcript item as the host sent it.
#[derive(Clone)]
pub struct Entry {
    pub item_id: String,
    pub kind: TranscriptKind,
    pub sequence: u64,
    pub revision: u64,
    pub metadata: TranscriptMetadata,
    pub view: TranscriptView,
    /// The vault is locked, so the view carries no content.
    pub content_locked: bool,
}

impl From<TranscriptEntry> for Entry {
    fn from(e: TranscriptEntry) -> Self {
        Self {
            kind: e.kind(),
            item_id: e.item_id,
            sequence: e.sequence,
            revision: e.revision,
            metadata: e.metadata.unwrap_or_default(),
            view: clipped_view(e.view),
            content_locked: e.content_locked,
        }
    }
}

impl Entry {
    pub fn from_durable(e: TranscriptDurableItem, content_locked: bool) -> Self {
        Self {
            kind: e.kind(),
            item_id: e.item_id,
            sequence: e.sequence,
            revision: e.revision,
            metadata: e.metadata.unwrap_or_default(),
            view: clipped_view(e.view),
            content_locked,
        }
    }

    pub fn from_event(e: TranscriptItemEvent) -> Self {
        Self {
            kind: e.kind(),
            item_id: e.item_id,
            sequence: e.sequence,
            revision: e.revision,
            metadata: e.metadata.unwrap_or_default(),
            view: clipped_view(e.view),
            content_locked: false,
        }
    }
}

/// A workspace's id and display name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    pub name: String,
}

/// What the main slot shows about the connection.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LinkState {
    Connecting,
    NotRunning,
    Untrusted(&'static str),
    VersionMismatch { host_versions: Vec<String> },
    Disconnected,
    Connected { host_version: String },
}

/// A change to the session the UI has selected, from its `transcript:<id>` topic.
pub enum Live {
    /// The snapshot: the open items, and whether the host holds content back (vault locked).
    Snapshot {
        entries: Vec<Entry>,
        content_locked: bool,
    },
    Item(Box<Entry>),
    /// A turn changed state (started, waiting, ended): the rows may have moved, the message holds nothing else.
    State,
    /// The text of items being written, from `transcript-delta:<id>`, and whether the host holds content back.
    Deltas {
        items: Vec<Delta>,
        content_locked: bool,
    },
    /// A topic had to be read again after a dropped message: whatever was lost shows in a rows read.
    Resync,
}

/// The streaming text of one item: a delta of `transcript-delta:<id>`. It carries text only; rows come from a rows read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delta {
    pub item_id: String,
    /// The revision of the item this view was published for; a durable item at a newer revision supersedes it.
    pub base_revision: u64,
    pub kind: TranscriptKind,
    pub text: String,
    /// The host cut this text, or it was cut here at the cap.
    pub truncated: bool,
}
