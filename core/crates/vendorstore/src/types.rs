//! What the store takes and returns. Protected content travels only as [`Secret`].

use fugue_platform::redact::Secret;

use crate::metadata::{EventMetadata, ItemMetadata};

/// Session control metadata. `process_pid`, `process_start_token` and `process_scope_unit` are the
/// identity a recovered process is verified by before it is signalled; the unit is empty when the
/// process was uncontained.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub vendor: String,
    pub account_id: String,
    pub role: String,
    pub state: String,
    pub last_sequence: i64,
    pub team_id: String,
    pub task_id: String,
    pub resume_handle: String,
    pub waiting_reason: String,
    pub approval_mode: String,
    pub close_reason: String,
    pub stop_proof: String,
    pub process_pid: i64,
    pub process_start_token: String,
    pub process_scope_unit: String,
    pub policy_revision: i64,
    pub created_at: String,
    pub updated_at: String,
    /// The workspace root the session was created in; empty for older sessions.
    pub workspace_id: String,
    pub workspace_root: String,
    pub model: String,
    pub effort: String,
    /// The mode the vendor reported as in effect, under its own name.
    pub permission_mode: String,
    /// The sealed payload holding the title; read it with `session_title`.
    pub title_payload_id: String,
    pub branch: String,
    pub worktree_path: String,
}

/// A vendor-domain event to append.
#[derive(Debug, Clone, Default)]
pub struct Event {
    pub kind: String,
    pub process_pid: i64,
    pub process_start_token: String,
    pub process_scope_unit: String,
    pub resume_handle: String,
    pub close_reason: String,
    pub state: String,
    pub waiting_reason: String,
    /// The mode the vendor confirmed; empty leaves the stored one.
    pub permission_mode: String,
    /// A change on a running session; `None` leaves the stored value and an empty string records
    /// the vendor's default.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The title the vendor reported; empty leaves the stored one. It is sealed as its own payload.
    pub title: Secret<String>,
    pub turn_id: String,
    pub turn_origin: String,
    pub outcome: String,
    pub failure_code: String,
    pub stop_proof: String,
    pub item: Option<Item>,
    /// On an item update: the item takes the place of this event in the session, under `item.turn_id`. Only for a
    /// message that waited for the vendor.
    pub moves: bool,
    /// No person and no vendor caused the event: it leaves `updated_at`, the session's last activity.
    pub quiet: bool,
    pub payload: Option<Secret<Vec<u8>>>,
}

impl Event {
    /// An event of type `kind` with every other field empty.
    pub fn new(kind: &str) -> Self {
        Self { kind: kind.to_owned(), ..Self::default() }
    }

    /// The plaintexts the event has to seal.
    pub(crate) fn plaintexts(&self) -> impl Iterator<Item = &[u8]> {
        let item = self.item.as_ref();
        let parts = [self.payload.as_ref(), item.and_then(|item| item.content.as_ref()), item.and_then(|item| item.raw.as_ref())];
        parts.into_iter().flatten().map(|data| data.reveal().as_slice()).chain([self.title.reveal().as_bytes()])
    }

    pub(crate) fn plaintext_bytes(&self) -> usize {
        self.plaintexts().map(<[u8]>::len).sum()
    }

    /// Whether the event carries anything that is sealed.
    pub(crate) fn is_protected(&self) -> bool {
        self.payload.is_some()
            || !self.title.is_empty()
            || self.item.as_ref().is_some_and(|item| item.content.is_some() || item.raw.is_some())
    }
}

/// A transcript item and its protected content.
#[derive(Debug, Clone, Default)]
pub struct Item {
    pub metadata: ItemMetadata,
    pub id: String,
    pub turn_id: String,
    pub kind: String,
    /// Zero for a new item; for an update, the revision being replaced.
    pub revision: i64,
    pub content: Option<Secret<Vec<u8>>>,
    pub raw: Option<Secret<Vec<u8>>>,
}

/// What an append stored.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Appended {
    /// The sequence of the last event.
    pub sequence: i64,
    /// For [`crate::VendorStore::append_items`]: the row of each event's item, as that event left
    /// it. A later event of the same batch may have changed it since.
    pub items: Vec<StoredItem>,
}

/// An event of the journal.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedEvent {
    pub sequence: i64,
    pub kind: String,
    pub payload_id: String,
    pub recorded_at: String,
    pub turn_origin: String,
    pub metadata: EventMetadata,
}

/// A transcript item as projected. `sequence` is that of its creation.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredItem {
    pub id: String,
    pub turn_id: String,
    pub kind: String,
    pub sequence: i64,
    pub revision: i64,
    pub payload_id: String,
    pub raw_payload_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub turn_origin: String,
    pub metadata: ItemMetadata,
}

/// A turn: `state` is `running` until it has an outcome, then `ended`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnState {
    pub id: String,
    pub origin: String,
    pub state: String,
    pub outcome: String,
}

/// One subagent run: its item and the newest items nested under it.
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentRun {
    pub items: Vec<StoredItem>,
    /// Older nested items were left out.
    pub truncated: bool,
}

/// A process whose lifetime may outlive the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub session_id: String,
    pub pid: i64,
    pub start_token: String,
    pub scope_unit: String,
    /// The session is closed but its process tree was never proved gone.
    pub closed_unproved: bool,
}
