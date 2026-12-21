//! Protobuf-to-domain conversion and approximate byte accounting for `ItemDetail` (FUG-553).

use super::detail::{
    DetailBody, DetailCut, DetailEntry, DetailLabels, DetailText, DiffBody, DiffFile, DiffHunk, DiffLine, DiffLineKind, EntriesBody,
    FetchedBody, ItemDetail, JiraBody, McpErrorBody, TableBody, TableCell, TableCellKind, TerminalBody, TerminalSpan,
};
use super::pb::transcript::transcript_item_detail_response::Body as PbBody;
use super::pb::transcript::{
    TranscriptDetailCut, TranscriptDetailEntry, TranscriptDetailLabels, TranscriptDetailText, TranscriptDiffBody, TranscriptDiffFile,
    TranscriptDiffHunk, TranscriptDiffLine, TranscriptDiffLineKind, TranscriptEntriesBody, TranscriptFetchedBody,
    TranscriptItemDetailResponse, TranscriptJiraBody, TranscriptMcpErrorBody, TranscriptTableBody, TranscriptTableCell,
    TranscriptTableCellKind, TranscriptTerminalBody, TranscriptTerminalSpan,
};

impl ItemDetail {
    /// Approximate heap byte footprint used by the store's detail cache budget.
    pub fn approx_bytes(&self) -> usize {
        let mut total = self.item_id.len() + self.locked_note.len() + self.title.len() + self.reason.len();
        total += self.labels.copy.len() + self.labels.copied.len() + self.labels.wrap.len();
        if let Some(cut) = &self.cut {
            total += cut.note.len() + cut.show_full_label.len();
        }
        if let Some(input) = &self.input {
            total += input.label.len() + input.text.len();
        }
        if let Some(body) = &self.body {
            total += body_approx_bytes(body);
        }
        total
    }
}

fn body_approx_bytes(body: &DetailBody) -> usize {
    match body {
        DetailBody::Diff(d) => d
            .files
            .iter()
            .map(|f| {
                f.path.len()
                    + f.old_path.len()
                    + f.hunks
                        .iter()
                        .map(|h| h.header.len() + h.lines.iter().map(|l| l.text.len() + 16).sum::<usize>())
                        .sum::<usize>()
            })
            .sum(),
        DetailBody::Terminal(t) => t.command_prefix.len() + t.command.len() + t.output.len() + t.spans.len() * 16,
        DetailBody::Entries(e) => e.note.len() + e.entries.iter().map(|i| i.path.len() + 8).sum::<usize>(),
        DetailBody::Report(t) | DetailBody::Json(t) | DetailBody::Text(t) => t.label.len() + t.text.len(),
        DetailBody::Fetched(f) => f.url.len() + f.output.len(),
        DetailBody::Table(t) => {
            t.note.len()
                + t.csv_text.len()
                + t.json_text.len()
                + t.raw.len()
                + t.columns.iter().map(String::len).sum::<usize>()
                + t.rows.iter().map(|r| r.iter().map(|c| c.text.len() + 4).sum::<usize>()).sum::<usize>()
        }
        DetailBody::Jira(j) => j.key.len() + j.title.len() + j.status_name.len() + j.status_category.len() + j.read_label.len(),
        DetailBody::McpError(m) => {
            m.code.len()
                + m.message.len()
                + m.details.len()
                + m.raw.len()
                + m.error_label.len()
                + m.show_details_label.len()
                + m.hide_details_label.len()
                + m.details_label.len()
                + m.raw_label.len()
        }
    }
}

impl From<TranscriptItemDetailResponse> for ItemDetail {
    fn from(r: TranscriptItemDetailResponse) -> Self {
        let locked = r.content_locked;
        Self {
            item_id: r.item_id,
            revision: r.revision,
            content_locked: locked,
            locked_note: r.locked_note,
            title: r.title,
            reason: if locked { String::new() } else { r.reason },
            labels: r.labels.map(map_labels).unwrap_or_default(),
            cut: if locked { None } else { r.cut.map(map_cut) },
            input: if locked { None } else { r.input.map(map_text) },
            body: if locked { None } else { r.body.map(map_body) },
        }
    }
}

fn map_labels(l: TranscriptDetailLabels) -> DetailLabels {
    DetailLabels { copy: l.copy, copied: l.copied, wrap: l.wrap }
}

fn map_cut(c: TranscriptDetailCut) -> DetailCut {
    DetailCut { omitted_bytes: c.omitted_bytes, note: c.note, show_full_label: c.show_full_label }
}

fn map_text(t: TranscriptDetailText) -> DetailText {
    DetailText { label: t.label, text: t.text }
}

fn map_body(body: PbBody) -> DetailBody {
    match body {
        PbBody::Diff(d) => DetailBody::Diff(map_diff(d)),
        PbBody::Terminal(t) => DetailBody::Terminal(map_terminal(t)),
        PbBody::Entries(e) => DetailBody::Entries(map_entries(e)),
        PbBody::Report(t) => DetailBody::Report(map_text(t)),
        PbBody::Fetched(f) => DetailBody::Fetched(map_fetched(f)),
        PbBody::Json(t) => DetailBody::Json(map_text(t)),
        PbBody::Table(t) => DetailBody::Table(map_table(t)),
        PbBody::Jira(j) => DetailBody::Jira(map_jira(j)),
        PbBody::McpError(m) => DetailBody::McpError(map_mcp_error(m)),
        PbBody::Text(t) => DetailBody::Text(map_text(t)),
    }
}

fn map_diff(d: TranscriptDiffBody) -> DiffBody {
    DiffBody { files: d.files.into_iter().map(map_diff_file).collect() }
}

fn map_diff_file(f: TranscriptDiffFile) -> DiffFile {
    DiffFile { path: f.path, old_path: f.old_path, added: f.added, removed: f.removed, hunks: f.hunks.into_iter().map(map_diff_hunk).collect() }
}

fn map_diff_hunk(h: TranscriptDiffHunk) -> DiffHunk {
    DiffHunk { header: h.header, old_start: h.old_start, new_start: h.new_start, lines: h.lines.into_iter().map(map_diff_line).collect() }
}

fn map_diff_line(l: TranscriptDiffLine) -> DiffLine {
    let kind = match TranscriptDiffLineKind::try_from(l.kind).unwrap_or(TranscriptDiffLineKind::Unspecified) {
        TranscriptDiffLineKind::Unspecified => DiffLineKind::Unspecified,
        TranscriptDiffLineKind::Context => DiffLineKind::Context,
        TranscriptDiffLineKind::Add => DiffLineKind::Add,
        TranscriptDiffLineKind::Del => DiffLineKind::Del,
    };
    DiffLine { kind, text: l.text, old_line: l.old_line, new_line: l.new_line }
}

fn map_terminal(t: TranscriptTerminalBody) -> TerminalBody {
    TerminalBody {
        command_prefix: t.command_prefix,
        command: t.command,
        output: t.output,
        spans: t.spans.into_iter().map(map_terminal_span).collect(),
    }
}

fn map_terminal_span(s: TranscriptTerminalSpan) -> TerminalSpan {
    TerminalSpan { start: s.start, end: s.end, fg: s.fg, bold: s.bold, dim: s.dim }
}

fn map_entries(e: TranscriptEntriesBody) -> EntriesBody {
    EntriesBody { entries: e.entries.into_iter().map(map_entry).collect(), total: e.total, note: e.note }
}

fn map_entry(e: TranscriptDetailEntry) -> DetailEntry {
    DetailEntry { path: e.path, line: e.line }
}

fn map_fetched(f: TranscriptFetchedBody) -> FetchedBody {
    FetchedBody { url: f.url, output: f.output }
}

fn map_table(t: TranscriptTableBody) -> TableBody {
    let rows = t.rows.into_iter().map(|r| r.cells.into_iter().map(map_cell).collect()).collect();
    TableBody {
        columns: t.columns,
        rows,
        total_rows: t.total_rows,
        note: t.note,
        csv_text: t.csv_text,
        json_text: t.json_text,
        copy_csv_label: t.copy_csv_label,
        copied_csv_label: t.copied_csv_label,
        copy_json_label: t.copy_json_label,
        copied_json_label: t.copied_json_label,
        raw: t.raw,
        table_label: t.table_label,
        raw_label: t.raw_label,
        empty_note: t.empty_note,
        rows_label: t.rows_label,
        columns_note: t.columns_note,
        copy_note: t.copy_note,
    }
}

fn map_cell(c: TranscriptTableCell) -> TableCell {
    let kind = match TranscriptTableCellKind::try_from(c.kind).unwrap_or(TranscriptTableCellKind::Unspecified) {
        TranscriptTableCellKind::Unspecified => TableCellKind::Unspecified,
        TranscriptTableCellKind::Null => TableCellKind::Null,
        TranscriptTableCellKind::Bool => TableCellKind::Bool,
        TranscriptTableCellKind::Number => TableCellKind::Number,
        TranscriptTableCellKind::String => TableCellKind::String,
        TranscriptTableCellKind::Json => TableCellKind::Json,
    };
    TableCell { kind, text: c.text }
}

fn map_jira(j: TranscriptJiraBody) -> JiraBody {
    JiraBody { key: j.key, title: j.title, status_name: j.status_name, status_category: j.status_category, read_label: j.read_label }
}

fn map_mcp_error(m: TranscriptMcpErrorBody) -> McpErrorBody {
    McpErrorBody {
        code: m.code,
        message: m.message,
        details: m.details,
        raw: m.raw,
        error_label: m.error_label,
        show_details_label: m.show_details_label,
        hide_details_label: m.hide_details_label,
        details_label: m.details_label,
        raw_label: m.raw_label,
    }
}
