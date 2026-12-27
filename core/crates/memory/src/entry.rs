//! The records of workspace memory and the inputs of its writes.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::time::Time;

/// Declares a closed set of words with their stored spelling.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $word:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $(#[doc = $word] $variant),+ }

        impl $name {
            /// The stored spelling.
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $word),+ }
            }

            /// The word with this spelling.
            pub fn parse(word: &str) -> Option<Self> {
                match word { $($word => Some(Self::$variant),)+ _ => None }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

words!(
    /// What an entry is.
    Kind { Pinned = "pinned", Fact = "fact", Decision = "decision", Convention = "convention", Howto = "howto", Note = "note" }
);
words!(
    /// Whether a person or an agent wrote the entry.
    Author { User = "user", Agent = "agent" }
);
words!(
    /// Where an entry is in its life.
    Validity { Valid = "valid", Superseded = "superseded", Invalid = "invalid" }
);
words!(
    /// Whether the files an entry is anchored to still are what they were.
    Freshness { Fresh = "fresh", Stale = "stale", Unknown = "unknown" }
);
words!(
    /// A write, as history and events name it.
    Operation { Add = "add", Update = "update", Invalidate = "invalidate", Restore = "restore", Verify = "verify" }
);

/// A workspace file a caller anchors an entry to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AnchorInput {
    /// The workspace root.
    #[serde(default)]
    pub root_name: String,
    /// The path inside it.
    #[serde(default)]
    pub rel_path: String,
}

/// A stored anchor with the SHA-256 of the file when it was written.
#[derive(Clone, PartialEq, Eq, Default, Hash)]
pub struct Anchor {
    /// The workspace root.
    pub root_name: String,
    /// The path inside it.
    pub rel_path: String,
    /// Lowercase hex; empty when the file could not be read at import time.
    pub content_hash: String,
}

/// An anchor and what reading its file found now.
#[derive(Clone, PartialEq, Eq)]
pub struct AnchorStatus {
    /// The stored anchor.
    pub anchor: Anchor,
    /// Fresh or stale.
    pub freshness: Freshness,
}

/// Who made the latest write.
#[derive(Clone, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct Provenance {
    /// The kind of caller.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub principal: String,
    /// The session of an agent's write.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    /// The role of that session.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// The run of a background write.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub run_id: String,
    /// The file an imported entry came from.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub import_file: String,
}

/// An entry as a read returns it.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    /// The identifier.
    pub id: String,
    /// The workspace it belongs to.
    pub workspace_id: String,
    /// What it is.
    pub kind: Kind,
    /// The short name, unique among the valid entries of a workspace.
    pub label: String,
    /// One line.
    pub summary: String,
    /// The text.
    pub body: String,
    /// Search words.
    pub keywords: Vec<String>,
    /// The anchored files.
    pub anchors: Vec<Anchor>,
    /// What the anchored files are now; empty for an entry that was not read from the store.
    pub anchor_statuses: Vec<AnchorStatus>,
    /// Who wrote it.
    pub author: Author,
    /// Whether a person stands behind it.
    pub verified: bool,
    /// Where it is in its life.
    pub validity: Validity,
    /// Why it was invalidated.
    pub invalid_reason: String,
    /// The entry that replaced it.
    pub superseded_by: String,
    /// Who made the latest write.
    pub provenance: Provenance,
    /// Counts the writes, from 1.
    pub revision: u64,
    /// When it was last written.
    pub updated_at: Time,
    /// All anchors fresh, any stale, or none.
    pub freshness: Freshness,
}

/// The identifiers and state of an entry, never its text.
impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("revision", &self.revision)
            .field("validity", &self.validity)
            .finish_non_exhaustive()
    }
}

/// One revision as it was written.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// The row.
    pub history_id: i64,
    /// The write.
    pub op: Operation,
    /// The session that made it; empty for a person's.
    pub session_id: String,
    /// The entry as it was after the write. `updated_at` is when that was; `anchor_statuses` is
    /// empty and `freshness` unknown.
    pub entry: Entry,
}

impl fmt::Debug for HistoryEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryEntry").field("history_id", &self.history_id).field("entry", &self.entry).finish_non_exhaustive()
    }
}

/// A new entry.
#[derive(Clone)]
pub struct AddInput {
    /// The workspace.
    pub workspace_id: String,
    /// What it is; `None` is refused.
    pub kind: Option<Kind>,
    /// The short name.
    pub label: String,
    /// One line.
    pub summary: String,
    /// The text.
    pub body: String,
    /// Search words.
    pub keywords: Vec<String>,
    /// Files to anchor to.
    pub anchors: Vec<AnchorInput>,
    /// Decides whether the entry is verified.
    pub author: Author,
    /// Who is writing.
    pub provenance: Provenance,
}

/// A replacement of an entry's content, on the revision the writer read.
#[derive(Clone)]
pub struct UpdateInput {
    /// The entry.
    pub id: String,
    /// The revision the writer read.
    pub expected_revision: u64,
    /// The new content.
    pub content: AddInput,
}

/// Marks an entry invalid, or superseded when a successor is named.
#[derive(Clone)]
pub struct InvalidateInput {
    /// The workspace.
    pub workspace_id: String,
    /// The entry.
    pub id: String,
    /// The revision the writer read.
    pub expected_revision: u64,
    /// Why.
    pub reason: String,
    /// The successor, or empty.
    pub superseded_by: String,
    /// Who decided.
    pub author: Author,
    /// Who is writing.
    pub provenance: Provenance,
}

/// Brings back the content of an earlier revision, as a person's write.
#[derive(Clone)]
pub struct RestoreInput {
    /// The workspace.
    pub workspace_id: String,
    /// The entry.
    pub id: String,
    /// The revision to bring back.
    pub restore_revision: u64,
    /// The revision the writer read.
    pub expected_revision: u64,
    /// Who is writing.
    pub provenance: Provenance,
}

/// Marks an entry verified by a person.
#[derive(Clone)]
pub struct VerifyInput {
    /// The workspace.
    pub workspace_id: String,
    /// The entry.
    pub id: String,
    /// The revision the person read.
    pub expected_revision: u64,
    /// Who is writing.
    pub provenance: Provenance,
}

/// A committed write, without any content of the entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenEvent {
    /// The entry.
    pub entry_id: String,
    /// Its workspace.
    pub workspace_id: String,
    /// The revision the write made.
    pub revision: u64,
    /// Who wrote.
    pub author: Author,
    /// What the write was.
    pub op: Operation,
    /// The valid, unverified entries of the workspace after the write.
    pub unverified_count: Option<u64>,
}
