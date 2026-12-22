//! Sample transcript detail states for offscreen screenshots (FUG-553).
//! Compiled only with `--features shots`.

use fugue_hostlink::pb::transcript::{
    TranscriptGroupEntry, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec, TranscriptWorkGroup,
};
use fugue_hostlink::{
    DetailBody, DetailCut, DetailLabels, DetailText, DiffBody, DiffFile, DiffHunk, DiffLine, DiffLineKind, Handle, ItemDetail, JiraBody,
    McpErrorBody, RowsUpdate, RowsWindow, TableBody, TableCell, TableCellKind, TerminalBody, TerminalSpan,
};
use gpui::{App, AppContext as _, Entity};

use crate::Transcript;

const SESSION_ID: &str = "shot-detail";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailScene {
    Diff,
    Terminal,
    Table,
    Jira,
    McpError,
    CutFailed,
}

fn labels() -> DetailLabels {
    DetailLabels { copy: "Copy".into(), copied: "Copied".into(), wrap: "Wrap".into() }
}

fn item_detail(item_id: &str, scene: DetailScene) -> ItemDetail {
    let base = |title: &str, body: DetailBody| ItemDetail {
        item_id: item_id.into(),
        revision: 1,
        content_locked: false,
        locked_note: String::new(),
        title: title.into(),
        reason: String::new(),
        labels: labels(),
        cut: None,
        input: None,
        body: Some(body),
    };
    match scene {
        DetailScene::Diff => base(
            "diff",
            DetailBody::Diff(DiffBody {
                files: vec![DiffFile {
                    path: "crates/ui-kit/src/rows.rs".into(),
                    old_path: "crates/ui-kit/src/old_rows.rs".into(),
                    added: 2,
                    removed: 1,
                    hunks: vec![DiffHunk {
                        header: "@@ -55,4 +55,5 @@".into(),
                        old_start: 55,
                        new_start: 55,
                        lines: vec![
                            DiffLine {
                                kind: DiffLineKind::Context,
                                text: "pub fn pressable(el: Stateful<Div>) -> Stateful<Div> {".into(),
                                old_line: 55,
                                new_line: 55,
                            },
                            DiffLine {
                                kind: DiffLineKind::Del,
                                text: "    el.on_click(move |_, _, cx| on_press(cx))".into(),
                                old_line: 56,
                                new_line: 0,
                            },
                            DiffLine {
                                kind: DiffLineKind::Add,
                                text: "    el.on_click(move |_, _, cx| on_click(cx))".into(),
                                old_line: 0,
                                new_line: 56,
                            },
                            DiffLine {
                                kind: DiffLineKind::Add,
                                text: "        .on_key_down(move |ev, _, cx| on_key(ev, cx))".into(),
                                old_line: 0,
                                new_line: 57,
                            },
                        ],
                    }],
                }],
            }),
        ),
        DetailScene::Terminal => {
            let output = "bright-black red green yellow blue magenta cyan white\n";
            let spans = vec![
                TerminalSpan { start: 0, end: 12, fg: 1, bold: false, dim: false },
                TerminalSpan { start: 13, end: 16, fg: 2, bold: true, dim: false },
                TerminalSpan { start: 17, end: 22, fg: 3, bold: false, dim: false },
                TerminalSpan { start: 23, end: 29, fg: 4, bold: false, dim: false },
                TerminalSpan { start: 30, end: 34, fg: 5, bold: false, dim: false },
                TerminalSpan { start: 35, end: 42, fg: 6, bold: false, dim: false },
                TerminalSpan { start: 43, end: 47, fg: 7, bold: false, dim: false },
                TerminalSpan { start: 48, end: 53, fg: 8, bold: false, dim: false },
            ];
            base(
                "shell",
                DetailBody::Terminal(TerminalBody {
                    command_prefix: "$ ".into(),
                    command: "cargo test --workspace".into(),
                    output: output.into(),
                    spans,
                }),
            )
        }
        DetailScene::Table => base(
            "query_rows",
            DetailBody::Table(TableBody {
                columns: vec!["id".into(), "name".into(), "ms".into(), "ok".into()],
                rows: vec![
                    vec![
                        TableCell { kind: TableCellKind::Number, text: "101".into() },
                        TableCell { kind: TableCellKind::String, text: "hostlink".into() },
                        TableCell { kind: TableCellKind::Number, text: "12.4".into() },
                        TableCell { kind: TableCellKind::Bool, text: "true".into() },
                    ],
                    vec![
                        TableCell { kind: TableCellKind::Number, text: "102".into() },
                        TableCell { kind: TableCellKind::String, text: "store".into() },
                        TableCell { kind: TableCellKind::Number, text: "48.0".into() },
                        TableCell { kind: TableCellKind::Null, text: "NULL".into() },
                    ],
                ],
                total_rows: 2,
                note: String::new(),
                csv_text: "id,name,ms,ok\n101,hostlink,12.4,true\n102,store,48.0,NULL".into(),
                json_text: r#"[{"id":101,"name":"hostlink","ms":12.4,"ok":true}]"#.into(),
                copy_csv_label: "Copy CSV".into(),
                copied_csv_label: "Copied CSV".into(),
                copy_json_label: "Copy JSON".into(),
                copied_json_label: "Copied JSON".into(),
                raw: "raw payload".into(),
                table_label: "Table".into(),
                raw_label: "Raw".into(),
                empty_note: "No rows".into(),
                rows_label: "2 rows".into(),
                columns_note: String::new(),
                copy_note: String::new(),
            }),
        ),
        DetailScene::Jira => base(
            "jira_get_issue",
            DetailBody::Jira(JiraBody {
                key: "FUG-553".into(),
                title: "Tool rows open to their detail (GPUI T.U3)".into(),
                status_name: "In Progress".into(),
                status_category: "in_progress".into(),
                read_label: "Read 2 min ago".into(),
            }),
        ),
        DetailScene::McpError => base(
            "mcp_tool",
            DetailBody::McpError(McpErrorBody {
                code: "E_TIMEOUT".into(),
                message: "Upstream tool timed out after 30s.".into(),
                details: "endpoint: /v1/search\nattempt: 2".into(),
                raw: r#"{"error":"E_TIMEOUT"}"#.into(),
                error_label: "Error".into(),
                show_details_label: "Show details".into(),
                hide_details_label: "Hide details".into(),
                details_label: "Details".into(),
                raw_label: "Raw".into(),
            }),
        ),
        DetailScene::CutFailed => {
            let mut d = base(
                "output",
                DetailBody::Text(DetailText { label: "output".into(), text: "error: assertion failed\n  left: 1\n right: 2".into() }),
            );
            d.reason = "exit code 101".into();
            d.cut = Some(DetailCut {
                omitted_bytes: 4096,
                note: "Showing the first part (4,096 bytes cut).".into(),
                show_full_label: "Show full output".into(),
            });
            d
        }
    }
}

fn spec_for(scene: DetailScene) -> TranscriptRowSpec {
    match scene {
        DetailScene::Diff => TranscriptRowSpec {
            verb: "edited".into(),
            label: "Edited".into(),
            object: "crates/ui-kit/src/rows.rs".into(),
            path: "crates/ui-kit/src/rows.rs".into(),
            added: 2,
            removed: 1,
            opens: true,
            detail_loading_label: "Loading…".into(),
            detail_failed_label: "Could not load detail.".into(),
            ..Default::default()
        },
        DetailScene::Terminal => TranscriptRowSpec {
            verb: "ran".into(),
            label: "Ran".into(),
            object: "cargo test --workspace".into(),
            command: "cargo test --workspace".into(),
            result: "ok".into(),
            opens: true,
            detail_loading_label: "Loading…".into(),
            detail_failed_label: "Could not load detail.".into(),
            ..Default::default()
        },
        DetailScene::Table => TranscriptRowSpec {
            verb: "called".into(),
            label: "Called".into(),
            object: "query_rows".into(),
            result: "2 rows".into(),
            opens: true,
            detail_loading_label: "Loading…".into(),
            detail_failed_label: "Could not load detail.".into(),
            ..Default::default()
        },
        DetailScene::Jira => TranscriptRowSpec {
            verb: "called".into(),
            label: "Called".into(),
            object: "jira_get_issue".into(),
            result: "FUG-553".into(),
            opens: true,
            detail_loading_label: "Loading…".into(),
            detail_failed_label: "Could not load detail.".into(),
            ..Default::default()
        },
        DetailScene::McpError => TranscriptRowSpec {
            verb: "called".into(),
            label: "Called".into(),
            object: "mcp_tool".into(),
            result: "failed".into(),
            result_danger: true,
            opens: true,
            detail_loading_label: "Loading…".into(),
            detail_failed_label: "Could not load detail.".into(),
            ..Default::default()
        },
        DetailScene::CutFailed => TranscriptRowSpec {
            verb: "ran".into(),
            label: "Ran".into(),
            object: "go test ./...".into(),
            command: "go test ./...".into(),
            result: "exit 101".into(),
            result_danger: true,
            opens: true,
            detail_loading_label: "Loading…".into(),
            detail_failed_label: "Could not load detail.".into(),
            ..Default::default()
        },
    }
}

/// Builds a live `Transcript` showing a single open work group containing the given FUG-553 detail scene.
pub fn detail_transcript(scene: DetailScene, cx: &mut App) -> Entity<Transcript> {
    let item_id = "item-1";
    let window = RowsWindow {
        rows: vec![TranscriptRowRecord {
            key: "work:item-1".into(),
            r#type: "work".into(),
            group: Some(TranscriptWorkGroup {
                item_ids: vec![item_id.into()],
                header: "Worked for 1s".into(),
                open_by_default: true,
                entries: vec![TranscriptGroupEntry { key: item_id.into(), item_id: item_id.into(), ..Default::default() }],
                ..Default::default()
            }),
            ..Default::default()
        }],
        items: vec![TranscriptRowItem { item_id: item_id.into(), revision: 1, sequence: 1, spec: Some(spec_for(scene)), message: None }],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    };
    let entity = cx.new(|cx| Transcript::live(Handle::closed(), cx));
    entity.update(cx, |t, cx| {
        t.seed(SESSION_ID, window, cx);
        if !matches!(scene, DetailScene::McpError | DetailScene::CutFailed) {
            t.toggle_open(&crate::tool_toggle_key(item_id), false, 0, cx);
        }
        t.apply_rows(
            RowsUpdate::Detail {
                session_id: SESSION_ID.into(),
                item_id: item_id.into(),
                full: false,
                result: Ok(Box::new(item_detail(item_id, scene))),
            },
            cx,
        );
    });
    entity
}
