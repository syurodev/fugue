//! What a Memory slot holds beside its kind (FUG-448): whose it is.
//!
//! Purpose: the plain values the grid keeps per slot and the layout document saves, with the bounds they must meet. Ids
//! come from an untrusted file: they are only text here, and `Debug` never prints them.
//! Owner: the store layer. Callers: `grid_payload.rs`, `layout_payload.rs`, and the memory module.

use std::fmt;

use crate::grid_types::SlotKind;
use crate::layout_doc::is_session_id;

#[derive(Clone, PartialEq, Eq)]
pub enum SlotPayload {
    Memory { workspace_id: String },
}

impl SlotPayload {
    pub fn kind(&self) -> SlotKind {
        match self {
            Self::Memory { .. } => SlotKind::Memory,
        }
    }

    /// True when both belong to the same owner, so only one of them may be open.
    pub fn same_owner(&self, other: &Self) -> bool {
        self == other
    }

    /// True when every value is within its bounds.
    pub fn is_usable(&self) -> bool {
        match self {
            Self::Memory { workspace_id } => is_session_id(workspace_id),
        }
    }
}

impl fmt::Debug for SlotPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Memory { .. } => f.debug_struct("Memory").finish_non_exhaustive(),
        }
    }
}
