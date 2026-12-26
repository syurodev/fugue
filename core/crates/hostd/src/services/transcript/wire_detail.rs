//! The opened detail of a row on the wire. The port of `internal/hostapi/transcript_detail_handler.go`
//! and `transcript_detail_proto.go`.
//!
//! ADR 0010: a body is decoded from JSON and from escape sequences, so every string is masked again.

use fugue_proto::generated::fugue::transcript::v1 as pb;
use fugue_proto::generated::fugue::transcript::v1::__buffa::oneof::transcript_item_detail_response::Body;
use fugue_transcript::{CellKind, Detail, DetailText, DiffBody, DiffLineKind, TableBody, TerminalBody};

use super::mask::Masker;
use super::wire::{u32_of, u64_of};
use super::wire_rows::Out;

fn count(value: i64) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(u32::MAX)
}

fn text_message(out: &Out<'_>, text: &DetailText) -> pb::TranscriptDetailText {
    pb::TranscriptDetailText { label: text.label.to_owned(), text: out.text(&text.text), ..Default::default() }
}

fn diff(out: &Out<'_>, body: &DiffBody) -> pb::TranscriptDiffBody {
    let kind = |kind: DiffLineKind| {
        use pb::TranscriptDiffLineKind as K;
        match kind {
            DiffLineKind::Context => K::TRANSCRIPT_DIFF_LINE_KIND_CONTEXT,
            DiffLineKind::Add => K::TRANSCRIPT_DIFF_LINE_KIND_ADD,
            DiffLineKind::Del => K::TRANSCRIPT_DIFF_LINE_KIND_DEL,
        }
    };
    let file = |file: &fugue_transcript::DiffFile| {
        let hunk = |hunk: &fugue_transcript::DiffHunk| {
            let line = |line: &fugue_transcript::DiffLine| pb::TranscriptDiffLine {
                kind: kind(line.kind).into(),
                text: out.text(&line.text),
                old_line: count(line.old_line),
                new_line: count(line.new_line),
                ..Default::default()
            };
            pb::TranscriptDiffHunk {
                header: out.text(&hunk.header),
                old_start: count(hunk.old_start),
                new_start: count(hunk.new_start),
                lines: hunk.lines.iter().map(line).collect(),
                ..Default::default()
            }
        };
        pb::TranscriptDiffFile {
            path: out.text(&file.path),
            old_path: out.text(&file.old_path),
            added: count(file.added),
            removed: count(file.removed),
            hunks: file.hunks.iter().map(hunk).collect(),
            ..Default::default()
        }
    };
    pb::TranscriptDiffBody { files: body.files.iter().map(file).collect(), ..Default::default() }
}

fn terminal(out: &Out<'_>, body: &TerminalBody) -> pb::TranscriptTerminalBody {
    let output = out.text(&body.output);
    let span = |span: &fugue_transcript::TerminalSpan| pb::TranscriptTerminalSpan {
        start: u32_of(span.start),
        end: u32_of(span.end),
        fg: u32::from(span.fg),
        bold: span.bold,
        dim: span.dim,
        ..Default::default()
    };
    // Spans are byte ranges of the output: none survive an output the mask changed.
    let spans = if output == body.output { body.spans.iter().map(span).collect() } else { Vec::new() };
    pb::TranscriptTerminalBody {
        command: out.text(&body.command),
        output,
        spans,
        command_prefix: body.command_prefix.to_owned(),
        ..Default::default()
    }
}

fn table(out: &Out<'_>, body: &TableBody) -> pb::TranscriptTableBody {
    let cell = |cell: &fugue_transcript::TableCell| {
        use pb::TranscriptTableCellKind as K;
        let kind = match cell.kind {
            CellKind::Null => K::TRANSCRIPT_TABLE_CELL_KIND_NULL,
            CellKind::Bool => K::TRANSCRIPT_TABLE_CELL_KIND_BOOL,
            CellKind::Number => K::TRANSCRIPT_TABLE_CELL_KIND_NUMBER,
            CellKind::String => K::TRANSCRIPT_TABLE_CELL_KIND_STRING,
            CellKind::Json => K::TRANSCRIPT_TABLE_CELL_KIND_JSON,
        };
        pb::TranscriptTableCell { kind: kind.into(), text: out.text(&cell.text), ..Default::default() }
    };
    let row =
        |row: &Vec<fugue_transcript::TableCell>| pb::TranscriptTableRow { cells: row.iter().map(cell).collect(), ..Default::default() };
    pb::TranscriptTableBody {
        columns: body.table.columns.iter().map(|column| out.text(column)).collect(),
        rows: body.table.rows.iter().map(row).collect(),
        total_rows: u32_of(body.table.total_rows),
        note: out.text(&body.note),
        csv_text: out.text(&body.csv),
        json_text: out.text(&body.json),
        copy_csv_label: body.copy_csv.to_owned(),
        copied_csv_label: body.copied_csv.to_owned(),
        copy_json_label: body.copy_json.to_owned(),
        copied_json_label: body.copied_json.to_owned(),
        raw: out.text(&body.raw),
        table_label: body.table_label.to_owned(),
        raw_label: body.raw_label.to_owned(),
        empty_note: body.empty_note.to_owned(),
        rows_label: out.text(&body.rows_label),
        columns_note: out.text(&body.columns_note),
        copy_note: body.copy_note.to_owned(),
        ..Default::default()
    }
}

/// The one body of an open detail.
fn body(out: &Out<'_>, detail: &Detail) -> Option<Body> {
    macro_rules! boxed {
        ($variant:ident, $message:expr) => {
            Some(Body::$variant(Box::new($message)))
        };
    }
    if let Some(body) = &detail.diff {
        return boxed!(Diff, diff(out, body));
    }
    if let Some(body) = &detail.terminal {
        return boxed!(Terminal, terminal(out, body));
    }
    if let Some(body) = &detail.entries {
        let entry = |entry: &fugue_transcript::DetailEntry| pb::TranscriptDetailEntry {
            path: out.text(&entry.path),
            line: u64_of(entry.line),
            ..Default::default()
        };
        let entries = body.entries.iter().map(entry).collect();
        let message = pb::TranscriptEntriesBody { entries, total: u32_of(body.total), note: out.text(&body.note), ..Default::default() };
        return boxed!(Entries, message);
    }
    if let Some(body) = &detail.report {
        return boxed!(Report, text_message(out, body));
    }
    if let Some(body) = &detail.fetched {
        let message = pb::TranscriptFetchedBody { url: out.text(&body.url), output: out.text(&body.output), ..Default::default() };
        return boxed!(Fetched, message);
    }
    if let Some(body) = &detail.json {
        return boxed!(Json, text_message(out, body));
    }
    if let Some(body) = &detail.table {
        return boxed!(Table, table(out, body));
    }
    if let Some(body) = &detail.jira {
        let message = pb::TranscriptJiraBody {
            key: out.text(&body.card.key),
            title: out.text(&body.card.title),
            status_name: out.text(&body.card.status_name),
            status_category: body.card.status_category.to_owned(),
            read_label: out.text(&body.read_label),
            ..Default::default()
        };
        return boxed!(Jira, message);
    }
    if let Some(body) = &detail.mcp_error {
        let message = pb::TranscriptMcpErrorBody {
            code: out.text(&body.error.code),
            message: out.text(&body.error.message),
            details: out.text(&body.error.details),
            raw: out.text(&body.raw),
            error_label: body.error_label.to_owned(),
            show_details_label: body.show_details.to_owned(),
            hide_details_label: body.hide_details.to_owned(),
            details_label: body.details_label.to_owned(),
            raw_label: body.raw_label.to_owned(),
            ..Default::default()
        };
        return boxed!(McpError, message);
    }
    boxed!(Text, text_message(out, detail.text.as_ref()?))
}

pub(super) fn response(id: String, revision: u64, detail: Detail, mask: &dyn Masker) -> pb::TranscriptItemDetailResponse {
    let out = Out(mask);
    let mut response = pb::TranscriptItemDetailResponse {
        item_id: id,
        revision,
        content_locked: detail.locked,
        locked_note: detail.locked_note.to_owned(),
        title: out.text(&detail.title),
        reason: out.text(&detail.reason),
        ..Default::default()
    };
    if detail.locked {
        return response;
    }
    response.labels = pb::TranscriptDetailLabels {
        copy: detail.labels.copy.to_owned(),
        copied: detail.labels.copied.to_owned(),
        wrap: detail.labels.wrap.to_owned(),
        ..Default::default()
    }
    .into();
    if let Some(cut) = &detail.cut {
        response.cut = pb::TranscriptDetailCut {
            omitted_bytes: cut.omitted_bytes,
            note: out.text(&cut.note),
            show_full_label: cut.show_full_label.to_owned(),
            ..Default::default()
        }
        .into();
    }
    if let Some(input) = &detail.input {
        response.input = text_message(&out, input).into();
    }
    response.body = body(&out, &detail);
    response
}
