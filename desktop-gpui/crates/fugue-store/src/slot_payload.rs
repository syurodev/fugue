//! What a File or Memory slot holds beside its kind (FUG-448): whose it is and, for a File slot, its tabs.
//!
//! Purpose: the plain values the grid keeps per slot and the layout document saves, with the bounds every one of them
//! must meet. Paths and ids come from an untrusted file or from a transcript: they are only text here, never opened, and
//! `Debug` never prints them.
//! Owner: the store layer. Callers: `grid_payload.rs`, `layout_payload.rs`, and the file and memory modules.

use std::fmt;

use crate::grid_types::SlotKind;
use crate::layout_doc::is_session_id;

/// The most tabs a File slot holds (Electron's `MAX_FILE_TABS`).
pub const MAX_FILE_TABS: usize = 20;
const MAX_PATH_BYTES: usize = 4096;
const MAX_ROOT_NAME_BYTES: usize = 256;
const MAX_SCHEMA_BYTES: usize = 512;

fn is_text(text: &str, max: usize) -> bool {
    text.len() <= max && !text.chars().any(char::is_control)
}

/// True for a path of 1 to 4096 bytes with no control or NUL character.
pub(crate) fn is_path(text: &str) -> bool {
    !text.is_empty() && is_text(text, MAX_PATH_BYTES)
}

/// True for a workspace root's name.
pub(crate) fn is_root_name(text: &str) -> bool {
    !text.is_empty() && is_text(text, MAX_ROOT_NAME_BYTES)
}

/// True for a schema or database name; empty is the connection's own.
pub(crate) fn is_schema(text: &str) -> bool {
    is_text(text, MAX_SCHEMA_BYTES)
}

/// What a `.sql` tab runs against: ids and a schema name, never SQL.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SqlChoice {
    pub connection_id: String,
    pub schema: String,
}

/// One open file: where it is and where the editor's caret and scroll were. Never its text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FileTab {
    /// The path as the reference wrote it; it is the tab's identity.
    pub path: String,
    pub line: Option<u32>,
    pub line_end: Option<u32>,
    pub caret: Option<u32>,
    pub scroll: Option<u32>,
    pub sql: Option<SqlChoice>,
}

impl FileTab {
    pub(crate) fn is_usable(&self) -> bool {
        is_path(&self.path) && self.sql.as_ref().is_none_or(|s| is_session_id(&s.connection_id) && is_schema(&s.schema))
    }
}

/// The tabs of a File slot and whose they are: a session's, or with no session a workspace root's (a new `.sql` file).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FileSlot {
    pub session_id: Option<String>,
    pub workspace_id: Option<String>,
    pub root_name: Option<String>,
    pub tabs: Vec<FileTab>,
    /// The index in `tabs` of the tab shown.
    pub active: usize,
}

#[derive(Clone, PartialEq, Eq)]
pub enum SlotPayload {
    File(FileSlot),
    Memory { workspace_id: String },
}

impl SlotPayload {
    pub fn kind(&self) -> SlotKind {
        match self {
            Self::File(_) => SlotKind::File,
            Self::Memory { .. } => SlotKind::Memory,
        }
    }

    /// True when both belong to the same owner, so only one of them may be open. A session's File slot is that
    /// session's whatever its workspace; one with no session is its workspace root's.
    pub fn same_owner(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => match (&a.session_id, &b.session_id) {
                (Some(a), Some(b)) => a == b,
                (None, None) => a.workspace_id == b.workspace_id && a.root_name == b.root_name,
                _ => false,
            },
            (Self::Memory { workspace_id: a }, Self::Memory { workspace_id: b }) => a == b,
            _ => false,
        }
    }

    /// True when it has an owner, at least one tab (a File), and every value is within its bounds.
    pub fn is_usable(&self) -> bool {
        match self {
            Self::File(file) => {
                (file.session_id.is_some() || file.workspace_id.is_some())
                    && [&file.session_id, &file.workspace_id].into_iter().flatten().all(|id| is_session_id(id))
                    && file.root_name.as_deref().is_none_or(is_root_name)
                    && (1..=MAX_FILE_TABS).contains(&file.tabs.len())
                    && file.active < file.tabs.len()
                    && file.tabs.iter().all(FileTab::is_usable)
            }
            Self::Memory { workspace_id } => is_session_id(workspace_id),
        }
    }
}

impl fmt::Debug for SqlChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqlChoice").finish_non_exhaustive()
    }
}

impl fmt::Debug for FileTab {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileTab").finish_non_exhaustive()
    }
}

impl fmt::Debug for FileSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileSlot").field("tabs", &self.tabs.len()).field("active", &self.active).finish_non_exhaustive()
    }
}

impl fmt::Debug for SlotPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(file) => file.fmt(f),
            Self::Memory { .. } => f.debug_struct("Memory").finish_non_exhaustive(),
        }
    }
}
