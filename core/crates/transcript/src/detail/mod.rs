//! The detail of an opened row: the typed body a client draws when a row opens, and the host's
//! wording around it. Every text here is untrusted data: displayed, never acted on, and no URL in a
//! body is ever fetched.

mod ansi;
mod build;
mod diff;
mod entries;
mod error;
mod guard;
mod jira;
mod structured;
mod table;

use std::time::SystemTime;

use crate::row::RowItem;
use crate::text::opaque_debug;
use crate::view::Redactor;

pub use ansi::{strip_ansi, Stripped, TerminalSpan};
pub use build::build_detail;
pub use diff::{parse_unified_diff, DiffFile, DiffHunk, DiffLine, DiffLineKind};
pub use error::{parse_mcp_error, McpError};
pub use guard::{
    MAX_COPY_BYTES, MAX_DIFF_LINES, MAX_INDENT_BYTES, MAX_NESTING, MAX_REASON_CHARS, MAX_RESPONSE_BYTES, MAX_TABLE_CELLS, MAX_TABLE_COLUMNS,
};
pub use jira::{jira_card_of, parse_jira_issue, JiraCard};
pub use table::{parse_tabular, pretty_json, CellKind, Table, TableCell, MAX_TABLE_ROWS};

/// A block taller than this many lines folds behind the client's own control.
pub const LONG_BLOCK_LINES: usize = 40;
/// A preview is the first this many lines of a text, or [`PREVIEW_BYTES`], whichever ends first.
pub const PREVIEW_LINES: usize = 10 * LONG_BLOCK_LINES;
/// The most bytes of a preview.
pub const PREVIEW_BYTES: usize = 32 << 10;
/// The most bytes of a full read, the bound of the stored content.
pub const FULL_BYTES: usize = 1 << 20;
/// The most file references of a listing or a search.
pub const MAX_ENTRIES: usize = 200;

/// The wording of the controls of a body.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct DetailLabels {
    pub copy: &'static str,
    pub copied: &'static str,
    pub wrap: &'static str,
}

/// A shortened text. `show_full_label` is empty when asking for the full text would show no more.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct DetailCut {
    pub omitted_bytes: u64,
    pub note: String,
    pub show_full_label: &'static str,
}

/// A block of plain text under a header.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct DetailText {
    pub label: &'static str,
    pub text: String,
}

/// The files of an edit.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct DiffBody {
    pub files: Vec<DiffFile>,
}

/// A command and its output with the escape sequences removed.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct TerminalBody {
    pub command: String,
    pub output: String,
    pub command_prefix: &'static str,
    pub spans: Vec<TerminalSpan>,
}

/// One file reference of a listing or a search; `line` is 0 for none.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct DetailEntry {
    pub path: String,
    pub line: i64,
}

/// The file references of a search or a listing.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct EntriesBody {
    pub entries: Vec<DetailEntry>,
    pub total: usize,
    pub note: String,
}

/// A page the tool fetched. The URL is data only.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct FetchedBody {
    pub url: String,
    pub output: String,
}

/// A data table with its copies and wording.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct TableBody {
    #[cfg_attr(test, serde(flatten))]
    pub table: Table,
    pub csv: String,
    pub json: String,
    pub raw: String,
    pub note: String,
    pub empty_note: &'static str,
    pub rows_label: String,
    pub columns_note: String,
    pub copy_note: &'static str,
    pub copy_csv: &'static str,
    pub copied_csv: &'static str,
    pub copy_json: &'static str,
    pub copied_json: &'static str,
    pub table_label: &'static str,
    pub raw_label: &'static str,
}

/// The card of a Jira issue read; `read_label` words when the result arrived.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct JiraBody {
    #[cfg_attr(test, serde(flatten))]
    pub card: JiraCard,
    pub read_label: String,
}

/// An error card with its wording.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct McpErrorBody {
    #[cfg_attr(test, serde(flatten))]
    pub error: McpError,
    pub raw: String,
    pub error_label: &'static str,
    pub show_details: &'static str,
    pub hide_details: &'static str,
    pub details_label: &'static str,
    pub raw_label: &'static str,
}

/// What a row shows when it opens. At most one body is set; a locked detail has none.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct Detail {
    pub locked: bool,
    pub locked_note: &'static str,
    /// The heading of the card.
    pub title: String,
    /// The first line of the output of a failed item.
    pub reason: String,
    pub labels: DetailLabels,
    pub cut: Option<DetailCut>,
    /// The input block of a tool that has no verb of its own, shown above its result.
    pub input: Option<DetailText>,
    pub diff: Option<DiffBody>,
    pub terminal: Option<TerminalBody>,
    pub entries: Option<EntriesBody>,
    pub report: Option<DetailText>,
    pub fetched: Option<FetchedBody>,
    pub json: Option<DetailText>,
    pub table: Option<TableBody>,
    pub jira: Option<JiraBody>,
    pub mcp_error: Option<McpErrorBody>,
    pub text: Option<DetailText>,
}

opaque_debug!(
    DetailLabels,
    DetailCut,
    DetailText,
    DiffBody,
    TerminalBody,
    DetailEntry,
    EntriesBody,
    FetchedBody,
    TableBody,
    JiraBody,
    McpErrorBody,
    Detail
);

impl Detail {
    /// Whether a body is set.
    pub fn has_body(&self) -> bool {
        self.diff.is_some()
            || self.terminal.is_some()
            || self.entries.is_some()
            || self.report.is_some()
            || self.fetched.is_some()
            || self.json.is_some()
            || self.table.is_some()
            || self.jira.is_some()
            || self.mcp_error.is_some()
            || self.text.is_some()
    }

    /// The answer while the vault is locked: no body and the host's reason.
    pub fn locked() -> Self {
        Self { locked: true, locked_note: "Locked. Unlock the vault to read this.", ..Self::default() }
    }
}

/// One stored item at its latest revision, redacted.
pub struct DetailSource<'a> {
    /// The item as its row reads it: the metadata and the display view.
    pub item: &'a RowItem,
    /// The session's vendor, for the exit notice.
    pub vendor: &'a str,
    /// The full redacted text of the item; the view's text is a cut of it.
    pub text: &'a [u8],
    /// The full redacted input of a tool call.
    pub input: &'a [u8],
    /// Read up to [`FULL_BYTES`] instead of the preview.
    pub full: bool,
    /// The time of the response.
    pub now: Option<SystemTime>,
    /// Masks the strings the host decodes or normalises: at decode time, before any cut, and once
    /// more after it. A raw piece of `text` or `input` is not run again.
    pub redactor: Option<&'a dyn Redactor>,
    /// Replaces [`MAX_RESPONSE_BYTES`] when above zero.
    pub budget: usize,
}

opaque_debug!(DetailSource<'_>);
