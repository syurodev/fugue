//! What the store answers. The texts that are sealed at rest are left out of every `Debug`.

use std::collections::BTreeMap;
use std::fmt;
use std::time::SystemTime;

use crate::types::{Kind, LinkSource, LinkState, LinkTargetKind, SnapshotSource, StatusCategory};

/// One work item with everything it holds. While the vault is locked the sealed fields (title,
/// snapshot, steps, note) are empty.
#[derive(Clone, PartialEq, Eq)]
pub struct WorkItem {
    /// The id of the item.
    pub item_id: String,
    /// Jira or local.
    pub kind: Kind,
    /// The Jira key; empty for a local item.
    pub external_key: String,
    /// The Jira site; empty for a local item.
    pub external_site: String,
    /// The key of a local item; empty for a Jira one.
    pub board_key: String,
    /// The workspace the item was made in.
    pub workspace_id: String,
    /// The group it is listed in.
    pub status_category: StatusCategory,
    /// When it was archived.
    pub archived_at: Option<SystemTime>,
    /// Grows with every change of the item; writes name the one they read.
    pub revision: u64,
    /// When it was made.
    pub created_at: SystemTime,
    /// When it last changed.
    pub updated_at: SystemTime,
    /// The vault was locked: the sealed fields were not read.
    pub vault_locked: bool,
    /// The title of a local item.
    pub title: String,
    /// The names of the workspace roots the item needs.
    pub roots: Vec<String>,
    /// The latest snapshot of a Jira item.
    pub snapshot: Option<Snapshot>,
    /// Its links, oldest first.
    pub links: Vec<Link>,
    /// Its checklist.
    pub steps: Vec<Step>,
    /// Its note.
    pub note: Option<Note>,
}

impl WorkItem {
    /// The key a person reads.
    pub fn key(&self) -> &str {
        key_of(self.kind, &self.external_key, &self.board_key)
    }
}

/// A work item as a list holds it. While the vault is locked the title and snapshot are empty.
#[derive(Clone, PartialEq, Eq)]
pub struct WorkItemSummary {
    /// The id of the item.
    pub item_id: String,
    /// Jira or local.
    pub kind: Kind,
    /// The Jira key; empty for a local item.
    pub external_key: String,
    /// The Jira site; empty for a local item.
    pub external_site: String,
    /// The key of a local item; empty for a Jira one.
    pub board_key: String,
    /// The workspace the item was made in.
    pub workspace_id: String,
    /// The group it is listed in.
    pub status_category: StatusCategory,
    /// When it was archived.
    pub archived_at: Option<SystemTime>,
    /// The revision of the item.
    pub revision: u64,
    /// When it was made.
    pub created_at: SystemTime,
    /// When it last changed.
    pub updated_at: SystemTime,
    /// The vault was locked: the sealed fields were not read.
    pub vault_locked: bool,
    /// The title of a local item.
    pub title: String,
    /// The latest snapshot of a Jira item.
    pub snapshot: Option<Snapshot>,
}

impl WorkItemSummary {
    /// The key a person reads.
    pub fn key(&self) -> &str {
        key_of(self.kind, &self.external_key, &self.board_key)
    }
}

fn key_of<'a>(kind: Kind, external_key: &'a str, board_key: &'a str) -> &'a str {
    match kind {
        Kind::Jira => external_key,
        Kind::Local => board_key,
    }
}

/// What a tracker said about a Jira issue at one time.
#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// How it was obtained.
    pub source: SnapshotSource,
    /// The name of the status. Stored unsealed.
    pub status_name: String,
    /// The group of the status.
    pub status_category: StatusCategory,
    /// When it was read.
    pub fetched_at: SystemTime,
    /// The summary of the issue.
    pub title: String,
    /// The display name of the assignee.
    pub assignee: String,
    /// The configured extra fields, by display name.
    pub fields: BTreeMap<String, String>,
}

/// A soft link from an item to a session, team, branch or pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The id of the link.
    pub link_id: String,
    /// The item it belongs to.
    pub item_id: String,
    /// What it points at.
    pub target_kind: LinkTargetKind,
    /// Which one.
    pub target_ref: String,
    /// What produced it last.
    pub source: LinkSource,
    /// Linked, suggested or dismissed.
    pub state: LinkState,
    /// When it was first seen.
    pub first_at: SystemTime,
    /// When it was last seen.
    pub last_at: SystemTime,
}

/// One checklist step.
#[derive(Clone, PartialEq, Eq)]
pub struct Step {
    /// The id of the step.
    pub step_id: String,
    /// Its place, from 0.
    pub position: u32,
    /// Ticked.
    pub done: bool,
    /// Its text.
    pub content: String,
}

/// The markdown note of an item.
#[derive(Clone, PartialEq, Eq)]
pub struct Note {
    /// Grows with every write; 0 stands for no note yet.
    pub revision: u64,
    /// The text.
    pub markdown: String,
}

/// The local key numbering of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    /// The workspace.
    pub workspace_id: String,
    /// The prefix of new keys.
    pub key_prefix: String,
    /// The number of the next key.
    pub next_number: i64,
    /// Grows with every allocation.
    pub revision: u64,
}

macro_rules! debug_without_content {
    ($name:ident: $($field:ident),+) => {
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name))$(.field(stringify!($field), &self.$field))+.finish_non_exhaustive()
            }
        }
    };
}

debug_without_content!(WorkItem: item_id, kind, status_category, revision, vault_locked);
debug_without_content!(WorkItemSummary: item_id, kind, status_category, revision, vault_locked);
debug_without_content!(Snapshot: source, status_category, fetched_at);
debug_without_content!(Step: step_id, position, done);
debug_without_content!(Note: revision);
