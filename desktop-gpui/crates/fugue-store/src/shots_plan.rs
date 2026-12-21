//! Sample transcript plan card, origin label and row chips states for offscreen screenshots (FUG-557).
//! Compiled only with `--features shots`.

use fugue_hostlink::pb::transcript::{
    transcript_row_spec::Detail as RowDetail, TranscriptGroupEntry, TranscriptMessageText, TranscriptPlanRow,
    TranscriptPlanStep, TranscriptRowChip, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec, TranscriptWorkGroup,
};
use fugue_hostlink::{Handle, RowsWindow};
use gpui::{App, AppContext as _, Entity};

use crate::Transcript;

const SESSION_ID: &str = "shot-plan";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanScene {
    PlanCard,
    PlanCardLocked,
    MessageOriginChips,
}

fn plan_card_window() -> RowsWindow {
    let item_id = "plan-1";
    let plan = TranscriptPlanRow {
        title: "Plan".into(),
        steps: vec![
            TranscriptPlanStep {
                text: "Read Electron PlanRow, MessageRows, QuotaHeavyChip, and ToolRow".into(),
                state: "completed".into(),
                state_label: "done".into(),
            },
            TranscriptPlanStep {
                text: "Implement trow_plan.rs with non-color state icons and locked hiding".into(),
                state: "in_progress".into(),
                state_label: "in progress".into(),
            },
            TranscriptPlanStep {
                text: "Add offscreen Dark & Light screenshot scenes".into(),
                state: "pending".into(),
                state_label: "pending".into(),
            },
            TranscriptPlanStep {
                text: "Run cargo test, clippy, and task arch".into(),
                state: "pending".into(),
                state_label: "pending".into(),
            },
        ],
        omitted: 3,
        note: "Showing first 100 of 103 steps.".into(),
        locked: false,
        locked_label: String::new(),
    };
    RowsWindow {
        rows: vec![TranscriptRowRecord { key: item_id.into(), r#type: "other".into(), item_id: item_id.into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: item_id.into(),
            revision: 1,
            sequence: 1,
            spec: Some(TranscriptRowSpec { detail: Some(RowDetail::Plan(plan)), ..Default::default() }),
            message: None,
        }],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    }
}

fn plan_card_locked_window() -> RowsWindow {
    let item_id = "plan-locked-1";
    let plan = TranscriptPlanRow {
        title: "Plan".into(),
        // Intentionally populated to verify the view renders zero step text when locked.
        steps: vec![TranscriptPlanStep {
            text: "MUST NOT APPEAR WHEN LOCKED".into(),
            state: "pending".into(),
            state_label: "pending".into(),
        }],
        omitted: 4,
        note: "MUST NOT APPEAR WHEN LOCKED".into(),
        locked: true,
        locked_label: "Locked".into(),
    };
    RowsWindow {
        rows: vec![TranscriptRowRecord { key: item_id.into(), r#type: "other".into(), item_id: item_id.into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: item_id.into(),
            revision: 1,
            sequence: 1,
            spec: Some(TranscriptRowSpec { detail: Some(RowDetail::Plan(plan)), ..Default::default() }),
            message: None,
        }],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    }
}

fn message_origin_chips_window() -> RowsWindow {
    let user_id = "user-origin-1";
    let tool_id = "tool-worker-1";
    RowsWindow {
        rows: vec![
            TranscriptRowRecord { key: user_id.into(), r#type: "user".into(), item_id: user_id.into(), ..Default::default() },
            TranscriptRowRecord {
                key: format!("work:{tool_id}"),
                r#type: "work".into(),
                group: Some(TranscriptWorkGroup {
                    item_ids: vec![tool_id.into()],
                    header: "Worked for 4s".into(),
                    running: false,
                    failed: 0,
                    duration_millis: 4000,
                    open_by_default: true,
                    failed_label: String::new(),
                    entries: vec![TranscriptGroupEntry {
                        key: tool_id.into(),
                        summary: false,
                        item_id: tool_id.into(),
                        verb: "ran".into(),
                        label: "Ran".into(),
                        ..Default::default()
                    }],
                }),
                ..Default::default()
            },
        ],
        items: vec![
            TranscriptRowItem {
                item_id: user_id.into(),
                revision: 1,
                sequence: 1,
                spec: Some(TranscriptRowSpec {
                    origin_label: "From lead".into(),
                    chips: vec![TranscriptRowChip {
                        kind: "quota_heavy".into(),
                        label: "Quota heavy".into(),
                        tooltip: "This command runs several model calls in one session.".into(),
                    }],
                    ..Default::default()
                }),
                message: Some(TranscriptMessageText {
                    text: "/swarm audit the transcript plan card and chip layout".into(),
                    time_label: "14:32".into(),
                    time_full: "Dec 21, 2026, 14:32".into(),
                    ..Default::default()
                }),
            },
            TranscriptRowItem {
                item_id: tool_id.into(),
                revision: 1,
                sequence: 2,
                spec: Some(TranscriptRowSpec {
                    verb: "ran".into(),
                    label: "Ran".into(),
                    object: "cargo test -p fugue-module-session".into(),
                    command: "cargo test -p fugue-module-session".into(),
                    result: "1.8s".into(),
                    chips: vec![TranscriptRowChip {
                        kind: "worker".into(),
                        label: "worker 7f3a".into(),
                        tooltip: "Worker 7f3a9c12".into(),
                    }],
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

/// Builds a live `Transcript` showing one FUG-557 scene.
pub fn plan_transcript(scene: PlanScene, cx: &mut App) -> Entity<Transcript> {
    let window = match scene {
        PlanScene::PlanCard => plan_card_window(),
        PlanScene::PlanCardLocked => plan_card_locked_window(),
        PlanScene::MessageOriginChips => message_origin_chips_window(),
    };
    let entity = cx.new(|cx| Transcript::live(Handle::closed(), cx));
    entity.update(cx, |t, cx| t.seed(SESSION_ID, window, cx));
    entity
}
