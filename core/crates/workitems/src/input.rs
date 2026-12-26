//! What the store is asked with. The texts are left out of every `Debug`.

use std::fmt;

use crate::records::WorkItemSummary;
use crate::types::{LinkSource, LinkState, LinkTargetKind, StatusCategory};

/// What a local item is made from.
#[derive(Clone, Default)]
pub struct CreateLocalInput {
    /// The workspace.
    pub workspace_id: String,
    /// Its name, for the prefix of its first board.
    pub workspace_name: String,
    /// The configured key prefix; empty for none.
    pub key_prefix_override: String,
    /// The title, 1 to 500 characters.
    pub title: String,
    /// `todo` when none.
    pub status_category: Option<StatusCategory>,
}

/// One step of a new checklist.
#[derive(Clone, Default)]
pub struct StepInput {
    /// The id of a step that is kept; empty for a new one.
    pub step_id: String,
    /// Ticked.
    pub done: bool,
    /// The text, 1 to 300 characters.
    pub content: String,
}

/// Which items a list holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ListView {
    /// Every matching item.
    #[default]
    All,
    /// Local items and items with a linked link.
    Mine,
}

/// What a list is filtered by.
#[derive(Debug, Clone, Default)]
pub struct ListFilter {
    /// One workspace; empty for all.
    pub workspace_id: String,
    /// Archived items too.
    pub include_archived: bool,
    /// One status group.
    pub status_category: Option<StatusCategory>,
    /// All or mine.
    pub view: ListView,
    /// The cursor of the page before; empty for the first page.
    pub cursor: String,
    /// The page size; 0 or more than 200 is 200.
    pub limit: usize,
}

/// One page of a list: newest change first, then by id.
#[derive(Debug, Clone)]
pub struct ListPage {
    /// The items.
    pub items: Vec<WorkItemSummary>,
    /// The cursor of the next page; empty on the last.
    pub next_cursor: String,
}

/// A link to make or to refresh.
#[derive(Debug, Clone)]
pub struct LinkInput {
    /// The item.
    pub item_id: String,
    /// What the link points at.
    pub target_kind: LinkTargetKind,
    /// Which one.
    pub target_ref: String,
    /// What saw it.
    pub source: LinkSource,
    /// Linked or suggested.
    pub state: LinkState,
}

/// A link to dismiss.
#[derive(Debug, Clone)]
pub struct DismissInput {
    /// The item.
    pub item_id: String,
    /// What the link points at.
    pub target_kind: LinkTargetKind,
    /// Which one.
    pub target_ref: String,
}

impl fmt::Debug for CreateLocalInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateLocalInput").field("workspace_id", &self.workspace_id).finish_non_exhaustive()
    }
}

impl fmt::Debug for StepInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StepInput").field("step_id", &self.step_id).field("done", &self.done).finish_non_exhaustive()
    }
}
