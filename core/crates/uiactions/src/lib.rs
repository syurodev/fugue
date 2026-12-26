//! Purpose: the screens an agent may open and prefill, and the checks every such request passes
//! before a window sees it. The Rust port of `internal/uiactions`. An agent only prefills: the
//! user saves, no field may hold a secret, and there is no path from here to a save.
//! Owner: interaction (FUG-623).
//! Callers: the host services that serve the agent's screen tools and the app's mute.
//!
//! Nothing here is stored beyond the process: a restart forgets the registry, the limits, the
//! mutes and what was opened. A refusal names a registered field at most and never repeats a value.

mod draft;
mod registry;
mod report;
mod service;
mod state;

pub use draft::{is_secret_name, DraftValue};
pub use registry::{Field, FieldType, ItemError, Registry, ResolveError, Screen};
pub use report::{AuditEntry, Code, FieldView, Kind, Ports, Refusal, Reply, Request, ScreenView, SessionInfo, Status};
pub use service::Service;

use std::collections::BTreeMap;
use std::time::Duration;

/// The saved item a module reads before a draft is checked: field name to saved value. It holds
/// no secret.
pub type Snapshot = BTreeMap<String, String>;

/// The requests a session may make in one [`RATE_WINDOW`].
pub const SESSION_LIMIT: usize = 10;
/// And a workspace.
pub const WORKSPACE_LIMIT: usize = 20;
/// The sliding window of both limits.
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// How long a declined draft silences a screen for a session.
pub const MUTE_DURATION: Duration = Duration::from_secs(10 * 60);
/// How long the item a session opened is remembered for a later prefill of that screen.
pub const OPENED_MEMORY: Duration = Duration::from_secs(10 * 60);
/// How long a published request stays valid.
pub const REQUEST_TTL: Duration = Duration::from_secs(30);
/// The values of one draft, in all.
pub const MAX_DRAFT_BYTES: usize = 8 << 10;
/// The fields of one draft.
pub const MAX_DRAFT_FIELDS: usize = 32;
/// The size of a value of a field that declares none.
pub const DEFAULT_FIELD_BYTES: usize = 1 << 10;
/// The longest item id.
pub const MAX_ITEM_ID_BYTES: usize = 256;
/// The longest session label, in characters.
const MAX_LABEL_CHARS: usize = 40;

#[cfg(test)]
mod tests;
