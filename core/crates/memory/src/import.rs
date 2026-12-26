//! Import of a `fugue-memory/1` file: a preview that writes nothing, and an apply of the person's
//! choices in one transaction, which fails when the workspace changed in between.

use std::collections::BTreeMap;

use crate::entry::Entry;
use crate::time::Time;

/// Puts the choices into the workspace.
mod apply;
/// Reads the file.
pub(crate) mod decode;
/// Compares the file with the workspace.
mod preview;
/// Counts what a preview holds.
mod size;

/// What an entry of the file is, compared with the workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportClass {
    /// Not there.
    Add,
    /// Already there, the same.
    Skip,
    /// Already there, different.
    Conflict,
    /// Its label belongs to another valid entry.
    LabelConflict,
    /// It cannot be imported.
    Rejected,
}

impl ImportClass {
    /// The word the Go host uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Skip => "skip",
            Self::Conflict => "conflict",
            Self::LabelConflict => "label_conflict",
            Self::Rejected => "rejected",
        }
    }
}

/// What to do with one entry of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportChoice {
    /// Leave the entry of the workspace.
    KeepLocal,
    /// Write the entry of the file.
    TakeImported,
    /// Write the entry of the file as a second entry.
    KeepBoth,
    /// Do nothing.
    Skip,
    /// Write the entry of the file under another label.
    Rename,
}

impl ImportChoice {
    /// The word the Go host uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KeepLocal => "keep_local",
            Self::TakeImported => "take_imported",
            Self::KeepBoth => "keep_both",
            Self::Skip => "skip",
            Self::Rename => "rename",
        }
    }
}

/// One entry of the file in a preview.
#[derive(Clone)]
pub struct PreviewItem {
    /// Names the item in the choices.
    pub item_id: String,
    /// The id in the file.
    pub entry_id: String,
    /// The label, or empty when it holds a secret.
    pub label: String,
    /// What it is.
    pub class: ImportClass,
    /// What happens without a choice.
    pub default_choice: ImportChoice,
    /// Why it cannot be imported.
    pub reject_reason: String,
    /// The entry of the workspace it meets.
    pub local: Option<Entry>,
    /// The entry of the file; none when it holds a secret or could not be read.
    pub imported: Option<Entry>,
}

/// A file compared with a workspace.
#[derive(Clone)]
pub struct Preview {
    /// The workspace name the file was exported from.
    pub workspace_name: String,
    /// When it was exported.
    pub exported_at: Time,
    /// Its entries.
    pub items: Vec<PreviewItem>,
    /// The revision of every entry the workspace had.
    pub(crate) revisions: BTreeMap<String, u64>,
    /// Which of them were valid, sorted.
    pub(crate) valid: Vec<String>,
    /// The file could not be read to its end: nothing of it may be applied.
    pub(crate) damaged: bool,
}

/// The person's answer for one item.
#[derive(Debug, Clone)]
pub struct Choice {
    /// The item.
    pub item_id: String,
    /// What to do; `None` takes the default.
    pub choice: Option<ImportChoice>,
    /// The label of a rename.
    pub new_label: String,
}

/// An apply of a preview.
pub struct ApplyInput {
    /// The workspace the preview was made for.
    pub workspace_id: String,
    /// The kind of caller.
    pub principal: String,
    /// The name of the file, for provenance.
    pub import_file: String,
    /// The choices.
    pub choices: Vec<Choice>,
}

/// What an apply wrote.
#[derive(Clone, Default)]
pub struct ApplyResult {
    /// The entries written.
    pub written: Vec<Entry>,
    /// New entries.
    pub added: u64,
    /// Replaced entries.
    pub updated: u64,
    /// Items left alone.
    pub skipped: u64,
}
