//! What a transcript item is. The shapes mirror the Fugue transcript: user bubbles, assistant
//! Markdown, fenced code, tool rows and small unified diffs.

use std::sync::Arc;

use gpui::SharedString;

/// `id` is stable for the life of the item (an index is not, once old items are dropped), so it keys
/// element state, the expanded set and the Markdown parse cache.
#[derive(Clone)]
pub struct Item {
    pub id: u64,
    pub kind: Kind,
}

#[derive(Clone)]
pub enum Kind {
    User(SharedString),
    /// Markdown source: paragraphs, inline code, links, lists, now and then a table or a fence.
    Assistant(SharedString),
    /// Markdown source of one fenced block, so highlighting goes through the same path as the
    /// fences inside assistant text.
    Code(SharedString),
    Tool(Arc<Tool>),
    Diff(Arc<Diff>),
    /// Anything the mapping has no richer row for (reasoning, notices, locked content): one muted line.
    Plain(SharedString),
}

#[derive(Clone, Copy)]
pub enum ToolIcon {
    Terminal,
    File,
    Search,
    Edit,
}

pub struct Tool {
    pub icon: ToolIcon,
    pub label: SharedString,
    pub detail: SharedString,
    /// Shown when the row is expanded.
    pub output: SharedString,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiffOp {
    Hunk,
    Context,
    Add,
    Remove,
}

pub struct DiffLine {
    pub op: DiffOp,
    pub text: SharedString,
}

pub struct Diff {
    pub path: SharedString,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<DiffLine>,
}
