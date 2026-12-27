//! Purpose: workspace memory: the entries a workspace keeps for people and agents, their history,
//! search, the session-start overview, the `fugue-memory/1` exchange file and the agent's memory
//! tools. The Rust port of `internal/workspacememory` and the memory part of `internal/app`; the
//! stored rows and the full-text index are the ones the Go host writes.
//! Owner: workspace memory (FUG-627).
//! Callers: the memory service of `fugue-hostd`. The service decides who may call what: this crate
//! trusts the workspace id and the author it is given.
//!
//! Everything read from an entry, an import file or a search query is untrusted. No error and no
//! `Debug` of this crate prints the text of an entry.

mod agent;
mod checks;
mod entry;
mod error;
mod export;
mod freshness;
mod gojson;
mod guarded;
mod import;
mod language;
mod masked;
mod news;
mod overview;
mod ports;
mod previews;
mod read;
mod refusals;
mod search;
mod sql;
mod store;
mod text;
mod time;
mod write;
mod yaml;

pub use agent::{instructions_preamble, AgentSession, AgentTools, Tool, ToolName, ToolPlan, SAFETY_GUIDANCE};
pub use entry::{
    AddInput, Anchor, AnchorInput, AnchorStatus, Author, Entry, Freshness, HistoryEntry, InvalidateInput, Kind, Operation, Provenance,
    RestoreInput, UpdateInput, Validity, VerifyInput, WrittenEvent,
};
pub use error::Failure;
pub use export::EXPORT_MAX_BYTES;
pub use guarded::CommitGate;
pub use import::{ApplyInput, ApplyResult, Choice, ImportChoice, ImportClass, Preview, PreviewItem};
pub use language::check_language;
pub use masked::Mask;
pub use news::{event_payload, snapshot_payload, MEMORY_EVENT, MEMORY_TOPIC};
pub use overview::{Overview, OverviewBlock, OverviewLine, OVERVIEW_BUDGET_BYTES};
pub use ports::{EventSink, Opening, Scanner, SecretScanner, WorkspaceFiles, Workspaces};
pub use previews::{Previews, PREVIEW_BYTES, PREVIEW_CAP, PREVIEW_TTL};
pub use read::ListFilter;
pub use search::{MaskedIndexes, SearchInput, SearchResult, SearchResults};
pub use store::{Limits, Memory, Parts};
pub use text::{is_format, is_print};
pub use time::Time;

#[cfg(test)]
mod tests;
