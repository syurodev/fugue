//! Purpose: work items: local tasks and tracker issues of a workspace, their soft links to
//! sessions, branches and pull requests, checklist steps, notes, local key boards, the change
//! journal, key detection in text and the reading of what a tracker's MCP tool returned. The Rust
//! port of the store and the rules of `internal/workitems`; the stored rows and sealed bytes are
//! the ones the Go host writes.
//! Owner: work items (FUG-628).
//! Callers: the work item service of `fugue-hostd`. The service decides who may call what: this
//! crate trusts the workspace id and the item id it is given.
//!
//! Titles, snapshot payloads, step texts and notes are sealed under the vault. While it is locked
//! the reads answer metadata only and every write of sealed content is refused. Text from a
//! session, a repository or a tracker is untrusted. No error and no `Debug` of this crate prints a
//! title, a step, a note or a snapshot.

mod auto;
mod create;
mod detect;
mod edit;
mod error;
mod gojson;
mod input;
mod journal;
mod keys;
mod links;
mod list;
mod ports;
mod read;
mod records;
mod seal;
mod snapshot;
mod state;
mod store;
mod time;
mod types;
mod upsert;

pub use auto::{AutoItem, AutoLink};
pub use detect::{detect_keys, parse_browse_url, project_from_key, KeyMatch, KnownProjects, MatchKind, MAX_DETECTED_KEYS};
pub use error::Failure;
pub use input::{CreateLocalInput, DismissInput, LinkInput, ListFilter, ListPage, ListView, StepInput};
pub use journal::{change_kind, Change, ChangesError, TopicSnapshot, JOURNAL_RETENTION, SNAPSHOT_MAX_ITEMS};
pub use keys::{default_key_prefix, validate_jira_key, validate_key_prefix};
pub use list::ItemRef;
pub use ports::{EventSink, RootCheck, RootChecker};
pub use records::{Board, Link, Note, Snapshot, Step, WorkItem, WorkItemSummary};
pub use snapshot::{parse_transcript_snapshot, MAX_SNAPSHOT_INPUT_BYTES};
pub use store::{Parts, WorkItems};
pub use types::{
    Kind, LinkSource, LinkState, LinkTargetKind, SnapshotSource, StatusCategory, DEFAULT_LIST_LIMIT, MAX_NOTE_BYTES, MAX_ROOTS,
    MAX_ROOT_NAME_BYTES, MAX_STEPS, MAX_STEP_CHARS, MAX_TITLE_CHARS,
};

#[cfg(test)]
mod tests;
