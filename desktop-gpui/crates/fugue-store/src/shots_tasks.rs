//! Sample transcript task controls, waiting row action, and notice banners for offscreen screenshots (FUG-556).
//! Compiled only with `--features shots`.

use fugue_hostlink::pb::transcript::{
    transcript_row_spec::Detail as RowDetail, TranscriptGroupEntry, TranscriptNoticeRow, TranscriptRowItem, TranscriptRowRecord,
    TranscriptRowSpec, TranscriptWorkGroup,
};
use fugue_hostlink::{Handle, RowsWindow};
use gpui::{App, AppContext as _, Entity};

use crate::{TaskControls, Transcript};

const SESSION_ID: &str = "shot-tasks";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TasksScene {
    TaskControlsRunning,
    WaitingRowAction,
    NoticeBanners,
}

fn task_controls_window() -> RowsWindow {
    let tool_id = "tool-run-1";
    let sub_id = "sub-bg-1";
    RowsWindow {
        rows: vec![TranscriptRowRecord {
            key: format!("work:{tool_id}"),
            r#type: "work".into(),
            group: Some(TranscriptWorkGroup {
                item_ids: vec![tool_id.into(), sub_id.into()],
                header: "Running cargo test".into(),
                running: true,
                failed: 0,
                duration_millis: 12000,
                open_by_default: true,
                failed_label: String::new(),
                entries: vec![
                    TranscriptGroupEntry {
                        key: tool_id.into(),
                        summary: false,
                        item_id: tool_id.into(),
                        verb: "ran".into(),
                        label: "Running".into(),
                        ..Default::default()
                    },
                    TranscriptGroupEntry {
                        key: sub_id.into(),
                        summary: false,
                        item_id: sub_id.into(),
                        verb: "subagent".into(),
                        label: "Subagent".into(),
                        ..Default::default()
                    },
                ],
            }),
            ..Default::default()
        }],
        items: vec![
            TranscriptRowItem {
                item_id: tool_id.into(),
                revision: 1,
                sequence: 1,
                spec: Some(TranscriptRowSpec {
                    verb: "ran".into(),
                    label: "Running".into(),
                    object: "cargo test --workspace".into(),
                    command: "cargo test --workspace".into(),
                    result: "running…".into(),
                    running: true,
                    opens: true,
                    task_id: "task-101".into(),
                    can_stop: true,
                    can_background: true,
                    ..Default::default()
                }),
                message: None,
            },
            TranscriptRowItem {
                item_id: sub_id.into(),
                revision: 1,
                sequence: 2,
                spec: Some(TranscriptRowSpec {
                    verb: "subagent".into(),
                    label: "Subagent".into(),
                    object: "Audit transcript rows".into(),
                    status_line: "In background".into(),
                    running: true,
                    task_id: "task-102".into(),
                    can_stop: true,
                    can_background: false,
                    ..Default::default()
                }),
                message: None,
            },
        ],
        has_more: false,
        next_before_sequence: 0,
        sequence: 2,
        start_sequence: 1,
        end_sequence: 2,
        partial_turn: false,
    }
}

fn waiting_row_window() -> RowsWindow {
    let approval_id = "wait-approval-1";
    let question_id = "wait-question-1";
    RowsWindow {
        rows: vec![TranscriptRowRecord {
            key: format!("work:{approval_id}"),
            r#type: "work".into(),
            group: Some(TranscriptWorkGroup {
                item_ids: vec![approval_id.into(), question_id.into()],
                header: "Waiting for your input".into(),
                running: true,
                failed: 0,
                duration_millis: 4000,
                open_by_default: true,
                failed_label: String::new(),
                entries: vec![
                    TranscriptGroupEntry {
                        key: approval_id.into(),
                        summary: false,
                        item_id: approval_id.into(),
                        verb: "approval".into(),
                        label: "Approval".into(),
                        ..Default::default()
                    },
                    TranscriptGroupEntry {
                        key: question_id.into(),
                        summary: false,
                        item_id: question_id.into(),
                        verb: "question".into(),
                        label: "Question".into(),
                        ..Default::default()
                    },
                ],
            }),
            ..Default::default()
        }],
        items: vec![
            TranscriptRowItem {
                item_id: approval_id.into(),
                revision: 1,
                sequence: 1,
                spec: Some(TranscriptRowSpec {
                    verb: "approval".into(),
                    label: "Approval".into(),
                    object: "Run database migration".into(),
                    warning: true,
                    action: "Open inbox".into(),
                    opens: true,
                    ..Default::default()
                }),
                message: None,
            },
            TranscriptRowItem {
                item_id: question_id.into(),
                revision: 1,
                sequence: 2,
                spec: Some(TranscriptRowSpec {
                    verb: "question".into(),
                    label: "Question".into(),
                    object: "Select target environment".into(),
                    warning: true,
                    action: "Answer".into(),
                    ..Default::default()
                }),
                message: None,
            },
        ],
        has_more: false,
        next_before_sequence: 0,
        sequence: 2,
        start_sequence: 1,
        end_sequence: 2,
        partial_turn: false,
    }
}

fn notice_item(id: &str, seq: u64, notice: TranscriptNoticeRow) -> (TranscriptRowRecord, TranscriptRowItem) {
    (
        TranscriptRowRecord { key: id.into(), r#type: "other".into(), item_id: id.into(), ..Default::default() },
        TranscriptRowItem {
            item_id: id.into(),
            revision: 1,
            sequence: seq,
            spec: Some(TranscriptRowSpec { detail: Some(RowDetail::Notice(notice)), ..Default::default() }),
            message: None,
        },
    )
}

fn notice_banners_window() -> RowsWindow {
    let entries = [
        notice_item(
            "notice-info",
            1,
            TranscriptNoticeRow {
                level: "info".into(),
                text: "Unsupported event: vendor.ping".into(),
                count: 3,
                count_label: "\u{00d7}3".into(),
                ..Default::default()
            },
        ),
        notice_item(
            "notice-warning",
            2,
            TranscriptNoticeRow {
                level: "warning".into(),
                text: "The vendor did not acknowledge your last answer. Stop the turn if it is stuck.".into(),
                stop: true,
                stop_label: "Stop".into(),
                ..Default::default()
            },
        ),
        notice_item(
            "notice-danger",
            3,
            TranscriptNoticeRow {
                level: "danger".into(),
                text: "Session stream disconnected before the turn completed.".into(),
                ..Default::default()
            },
        ),
        notice_item(
            "notice-locked",
            4,
            TranscriptNoticeRow {
                level: "warning".into(),
                // Intentionally populated to verify zero text leaks when locked == true.
                text: "MUST NOT APPEAR WHEN LOCKED".into(),
                count: 2,
                count_label: "\u{00d7}2".into(),
                locked: true,
                locked_label: "Locked".into(),
                ..Default::default()
            },
        ),
    ];
    let (rows, items) = entries.into_iter().unzip();
    RowsWindow {
        rows,
        items,
        has_more: false,
        next_before_sequence: 0,
        sequence: 4,
        start_sequence: 1,
        end_sequence: 4,
        partial_turn: false,
    }
}

/// Builds a live `Transcript` showing one FUG-556 scene.
pub fn tasks_transcript(scene: TasksScene, cx: &mut App) -> Entity<Transcript> {
    let window = match scene {
        TasksScene::TaskControlsRunning => task_controls_window(),
        TasksScene::WaitingRowAction => waiting_row_window(),
        TasksScene::NoticeBanners => notice_banners_window(),
    };
    let entity = cx.new(|cx| Transcript::live(Handle::closed(), cx));
    entity.update(cx, |t, cx| {
        t.seed(SESSION_ID, window, cx);
        if scene == TasksScene::TaskControlsRunning {
            t.set_task_controls(TaskControls { enabled: true, background_label: "Background".into(), stop_label: "Stop".into() }, cx);
        }
    });
    entity
}
