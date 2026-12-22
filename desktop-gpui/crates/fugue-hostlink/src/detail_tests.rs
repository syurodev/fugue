//! Unit tests for `ItemDetail` decoding and mapping across all 10 body variants.

use super::*;
use crate::pb::transcript::transcript_item_detail_response::Body as PbBody;
use crate::pb::transcript::{
    TranscriptDetailCut, TranscriptDetailEntry, TranscriptDetailLabels, TranscriptDetailText, TranscriptDiffBody, TranscriptDiffFile,
    TranscriptDiffHunk, TranscriptDiffLine, TranscriptDiffLineKind, TranscriptEntriesBody, TranscriptFetchedBody,
    TranscriptItemDetailResponse, TranscriptJiraBody, TranscriptMcpErrorBody, TranscriptTableBody, TranscriptTableCell,
    TranscriptTableCellKind, TranscriptTableRow, TranscriptTerminalBody, TranscriptTerminalSpan,
};

fn base(body: Option<PbBody>) -> TranscriptItemDetailResponse {
    TranscriptItemDetailResponse {
        item_id: "item-1".into(),
        revision: 7,
        content_locked: false,
        locked_note: String::new(),
        title: "output".into(),
        reason: "exit 1".into(),
        labels: Some(TranscriptDetailLabels { copy: "Copy".into(), copied: "Copied".into(), wrap: "Wrap".into() }),
        cut: Some(TranscriptDetailCut { omitted_bytes: 1024, note: "1,024 bytes cut".into(), show_full_label: "Show full output".into() }),
        input: Some(TranscriptDetailText { label: "input".into(), text: r#"{"a":1}"#.into() }),
        body,
    }
}

#[test]
fn locked_response_drops_body_input_cut_and_reason() {
    let mut pb = base(Some(PbBody::Text(TranscriptDetailText { label: "output".into(), text: "secret".into() })));
    pb.content_locked = true;
    pb.locked_note = "Vault is locked.".into();
    let d = ItemDetail::from(pb);
    assert!(d.content_locked);
    assert_eq!(d.locked_note, "Vault is locked.");
    assert!(d.body.is_none());
    assert!(d.input.is_none());
    assert!(d.cut.is_none());
    assert!(d.reason.is_empty());
}

#[test]
fn maps_diff_variant() {
    let pb = base(Some(PbBody::Diff(TranscriptDiffBody {
        files: vec![TranscriptDiffFile {
            path: "a.rs".into(),
            old_path: "old.rs".into(),
            added: 2,
            removed: 1,
            hunks: vec![TranscriptDiffHunk {
                header: "@@ -1 +1 @@".into(),
                old_start: 1,
                new_start: 1,
                lines: vec![
                    TranscriptDiffLine { kind: TranscriptDiffLineKind::Context as i32, text: "ctx".into(), old_line: 1, new_line: 1 },
                    TranscriptDiffLine { kind: TranscriptDiffLineKind::Del as i32, text: "old".into(), old_line: 2, new_line: 0 },
                    TranscriptDiffLine { kind: TranscriptDiffLineKind::Add as i32, text: "new".into(), old_line: 0, new_line: 2 },
                ],
            }],
        }],
    })));
    let d = ItemDetail::from(pb);
    let Some(DetailBody::Diff(diff)) = d.body else { panic!("expected diff") };
    assert_eq!(diff.files[0].path, "a.rs");
    assert_eq!(diff.files[0].old_path, "old.rs");
    assert_eq!(diff.files[0].hunks[0].lines[1].kind, DiffLineKind::Del);
    assert_eq!(diff.files[0].hunks[0].lines[2].kind, DiffLineKind::Add);
}

#[test]
fn maps_terminal_entries_report_fetched_json_and_text() {
    let term = ItemDetail::from(base(Some(PbBody::Terminal(TranscriptTerminalBody {
        command_prefix: "$ ".into(),
        command: "ls".into(),
        output: "hi".into(),
        spans: vec![TranscriptTerminalSpan { start: 0, end: 2, fg: 3, bold: true, dim: false }],
    }))));
    let Some(DetailBody::Terminal(t)) = term.body else { panic!("expected terminal") };
    assert_eq!((t.command_prefix.as_str(), t.command.as_str(), t.spans[0].fg, t.spans[0].bold), ("$ ", "ls", 3, true));

    let ent = ItemDetail::from(base(Some(PbBody::Entries(TranscriptEntriesBody {
        entries: vec![TranscriptDetailEntry { path: "src/lib.rs".into(), line: 42 }],
        total: 300,
        note: "first 200".into(),
    }))));
    let Some(DetailBody::Entries(e)) = ent.body else { panic!("expected entries") };
    assert_eq!((e.entries[0].path.as_str(), e.entries[0].line, e.total), ("src/lib.rs", 42, 300));

    let rep = ItemDetail::from(base(Some(PbBody::Report(TranscriptDetailText { label: "result".into(), text: "done".into() }))));
    assert!(matches!(rep.body, Some(DetailBody::Report(DetailText { ref label, ref text })) if label == "result" && text == "done"));

    let fet =
        ItemDetail::from(base(Some(PbBody::Fetched(TranscriptFetchedBody { url: "https://example.com".into(), output: "ok".into() }))));
    assert!(
        matches!(fet.body, Some(DetailBody::Fetched(FetchedBody { ref url, ref output })) if url == "https://example.com" && output == "ok")
    );

    let js = ItemDetail::from(base(Some(PbBody::Json(TranscriptDetailText { label: "json".into(), text: "{}".into() }))));
    assert!(matches!(js.body, Some(DetailBody::Json(DetailText { ref label, ref text })) if label == "json" && text == "{}"));

    let txt = ItemDetail::from(base(Some(PbBody::Text(TranscriptDetailText { label: "output".into(), text: "plain".into() }))));
    assert!(matches!(txt.body, Some(DetailBody::Text(DetailText { ref label, ref text })) if label == "output" && text == "plain"));
}

#[test]
fn maps_table_jira_and_mcp_error() {
    let table = ItemDetail::from(base(Some(PbBody::Table(TranscriptTableBody {
        columns: vec!["n".into(), "ok".into()],
        rows: vec![TranscriptTableRow {
            cells: vec![
                TranscriptTableCell { kind: TranscriptTableCellKind::Number as i32, text: "42".into() },
                TranscriptTableCell { kind: TranscriptTableCellKind::Bool as i32, text: "true".into() },
            ],
        }],
        total_rows: 10,
        note: "1 of 10".into(),
        csv_text: "n,ok\n42,true".into(),
        json_text: r#"[{"n":42,"ok":true}]"#.into(),
        copy_csv_label: "Copy CSV".into(),
        copied_csv_label: "Copied CSV".into(),
        copy_json_label: "Copy JSON".into(),
        copied_json_label: "Copied JSON".into(),
        raw: "raw".into(),
        table_label: "Table".into(),
        raw_label: "Raw".into(),
        empty_note: "Empty".into(),
        rows_label: "1 row".into(),
        columns_note: "".into(),
        copy_note: "".into(),
    }))));
    let Some(DetailBody::Table(tb)) = table.body else { panic!("expected table") };
    assert_eq!(tb.rows[0][0].kind, TableCellKind::Number);
    assert_eq!(tb.rows[0][1].kind, TableCellKind::Bool);
    assert_eq!(tb.copy_csv_label, "Copy CSV");

    let jira = ItemDetail::from(base(Some(PbBody::Jira(TranscriptJiraBody {
        key: "FUG-553".into(),
        title: "Tool rows open".into(),
        status_name: "In Progress".into(),
        status_category: "in_progress".into(),
        read_label: "Read now".into(),
    }))));
    let Some(DetailBody::Jira(j)) = jira.body else { panic!("expected jira") };
    assert_eq!((j.key.as_str(), j.status_category.as_str()), ("FUG-553", "in_progress"));

    let err = ItemDetail::from(base(Some(PbBody::McpError(TranscriptMcpErrorBody {
        code: "E_FAIL".into(),
        message: "boom".into(),
        details: "more".into(),
        raw: "{}".into(),
        error_label: "Error".into(),
        show_details_label: "Show details".into(),
        hide_details_label: "Hide details".into(),
        details_label: "Details".into(),
        raw_label: "Raw".into(),
    }))));
    let Some(DetailBody::McpError(m)) = err.body else { panic!("expected mcp error") };
    assert_eq!((m.code.as_str(), m.show_details_label.as_str()), ("E_FAIL", "Show details"));
}

#[test]
fn approx_bytes_accounts_for_text() {
    let d = ItemDetail::from(base(Some(PbBody::Text(TranscriptDetailText { label: "out".into(), text: "x".repeat(100) }))));
    assert!(d.approx_bytes() >= 100);
}
