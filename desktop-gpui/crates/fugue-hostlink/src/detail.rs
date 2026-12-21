//! Typed domain model for `TranscriptService.TranscriptItemDetail` (FUG-547, FUG-553).
//!
//! Defines the Rust structs converted from `TranscriptItemDetailResponse` in `detail_map.rs`.

/// Typed RPC error codes the host returns for an item that is only streaming (not stored yet) or not openable.
pub const CODE_ITEM_NOT_FOUND: &str = "transcript.item_not_found";
pub const CODE_ITEM_NOT_OPENABLE: &str = "transcript.item_not_openable";

/// The typed detail of one opened transcript item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemDetail {
    pub item_id: String,
    pub revision: u64,
    pub content_locked: bool,
    pub locked_note: String,
    pub title: String,
    pub reason: String,
    pub labels: DetailLabels,
    pub cut: Option<DetailCut>,
    pub input: Option<DetailText>,
    pub body: Option<DetailBody>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DetailLabels {
    pub copy: String,
    pub copied: String,
    pub wrap: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailCut {
    pub omitted_bytes: u64,
    pub note: String,
    pub show_full_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailText {
    pub label: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailBody {
    Diff(DiffBody),
    Terminal(TerminalBody),
    Entries(EntriesBody),
    Report(DetailText),
    Fetched(FetchedBody),
    Json(DetailText),
    Table(TableBody),
    Jira(JiraBody),
    McpError(McpErrorBody),
    Text(DetailText),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffBody {
    pub files: Vec<DiffFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffFile {
    pub path: String,
    pub old_path: String,
    pub added: u32,
    pub removed: u32,
    pub hunks: Vec<DiffHunk>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: String,
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLineKind {
    Unspecified,
    Context,
    Add,
    Del,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
    pub old_line: u32,
    pub new_line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalBody {
    pub command_prefix: String,
    pub command: String,
    pub output: String,
    pub spans: Vec<TerminalSpan>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSpan {
    pub start: u32,
    pub end: u32,
    pub fg: u32,
    pub bold: bool,
    pub dim: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntriesBody {
    pub entries: Vec<DetailEntry>,
    pub total: u32,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailEntry {
    pub path: String,
    pub line: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchedBody {
    pub url: String,
    pub output: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableBody {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<TableCell>>,
    pub total_rows: u32,
    pub note: String,
    pub csv_text: String,
    pub json_text: String,
    pub copy_csv_label: String,
    pub copied_csv_label: String,
    pub copy_json_label: String,
    pub copied_json_label: String,
    pub raw: String,
    pub table_label: String,
    pub raw_label: String,
    pub empty_note: String,
    pub rows_label: String,
    pub columns_note: String,
    pub copy_note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableCellKind {
    Unspecified,
    Null,
    Bool,
    Number,
    String,
    Json,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableCell {
    pub kind: TableCellKind,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JiraBody {
    pub key: String,
    pub title: String,
    pub status_name: String,
    pub status_category: String,
    pub read_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpErrorBody {
    pub code: String,
    pub message: String,
    pub details: String,
    pub raw: String,
    pub error_label: String,
    pub show_details_label: String,
    pub hide_details_label: String,
    pub details_label: String,
    pub raw_label: String,
}

#[cfg(test)]
#[path = "detail_tests.rs"]
mod tests;
