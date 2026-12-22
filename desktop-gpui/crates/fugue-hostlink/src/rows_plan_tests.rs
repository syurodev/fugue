//! Unit tests for `TranscriptPlanRow`, `origin_label`, and `TranscriptRowChip` decoding (FUG-557).

use prost::Message as _;

use crate::pb::transcript::{
    transcript_row_spec::Detail, TranscriptPlanRow, TranscriptPlanStep, TranscriptRowChip, TranscriptRowItem,
    TranscriptRowRecord, TranscriptRowSpec, TranscriptRowsResponse,
};
use crate::rows::RowsWindow;

fn empty_response(count: usize) -> TranscriptRowsResponse {
    let items = (0..count)
        .map(|i| TranscriptRowItem { item_id: format!("i-{i}"), revision: 1, sequence: (i + 1) as u64, ..Default::default() })
        .collect();
    let rows = (0..count)
        .map(|i| TranscriptRowRecord { key: format!("i-{i}"), item_id: format!("i-{i}"), ..Default::default() })
        .collect();
    TranscriptRowsResponse { rows, items, sequence: count as u64, start_sequence: 1, end_sequence: count as u64, ..Default::default() }
}

#[test]
fn a_window_keeps_plan_rows_origin_labels_and_chips() {
    let plan = TranscriptPlanRow {
        title: "Plan".into(),
        steps: vec![
            TranscriptPlanStep { text: "Read files".into(), state: "completed".into(), state_label: "done".into() },
            TranscriptPlanStep { text: "Edit row".into(), state: "in_progress".into(), state_label: "in progress".into() },
            TranscriptPlanStep { text: "Run tests".into(), state: "pending".into(), state_label: "pending".into() },
        ],
        omitted: 2,
        note: "Showing first 100 of 102 steps.".into(),
        locked: false,
        locked_label: String::new(),
    };
    let locked_plan = TranscriptPlanRow {
        title: "Plan".into(),
        steps: Vec::new(),
        omitted: 0,
        note: String::new(),
        locked: true,
        locked_label: "Locked".into(),
    };
    let quota_chip = TranscriptRowChip {
        kind: "quota_heavy".into(),
        label: "Quota heavy".into(),
        tooltip: "Uses multiple model runs.".into(),
    };
    let worker_chip = TranscriptRowChip { kind: "worker".into(), label: "worker a1b2".into(), tooltip: "Worker a1b2c3d4".into() };

    let mut r = empty_response(4);
    r.items[0].spec = Some(TranscriptRowSpec { detail: Some(Detail::Plan(plan.clone())), ..Default::default() });
    r.items[1].spec = Some(TranscriptRowSpec { detail: Some(Detail::Plan(locked_plan.clone())), ..Default::default() });
    r.items[2].spec =
        Some(TranscriptRowSpec { origin_label: "From lead".into(), chips: vec![quota_chip.clone()], ..Default::default() });
    r.items[3].spec = Some(TranscriptRowSpec { chips: vec![worker_chip.clone()], ..Default::default() });

    let encoded = r.encode_to_vec();
    let decoded = TranscriptRowsResponse::decode(encoded.as_slice()).unwrap();
    let window = RowsWindow::try_from(decoded).unwrap();

    assert_eq!(window.items[0].spec.as_ref().and_then(|s| s.detail.clone()), Some(Detail::Plan(plan)));
    assert_eq!(window.items[1].spec.as_ref().and_then(|s| s.detail.clone()), Some(Detail::Plan(locked_plan)));
    let user_spec = window.items[2].spec.as_ref().unwrap();
    assert_eq!(user_spec.origin_label, "From lead");
    assert_eq!(user_spec.chips, vec![quota_chip]);
    assert_eq!(window.items[3].spec.as_ref().unwrap().chips, vec![worker_chip]);
}

#[test]
fn a_window_keeps_task_controls_and_notice_fields() {
    use crate::pb::transcript::TranscriptNoticeRow;
    let notice = TranscriptNoticeRow {
        level: "warning".into(),
        text: "Waiting for acknowledgement".into(),
        count: 3,
        count_label: "\u{00d7}3".into(),
        stop: true,
        stop_label: "Stop".into(),
        locked: false,
        locked_label: String::new(),
    };
    let mut r = empty_response(2);
    r.items[0].spec = Some(TranscriptRowSpec {
        task_id: "task-7".into(),
        can_stop: true,
        can_background: true,
        running: true,
        ..Default::default()
    });
    r.items[1].spec = Some(TranscriptRowSpec { detail: Some(Detail::Notice(notice.clone())), ..Default::default() });

    let encoded = r.encode_to_vec();
    let decoded = TranscriptRowsResponse::decode(encoded.as_slice()).unwrap();
    let window = RowsWindow::try_from(decoded).unwrap();
    let tool = window.items[0].spec.as_ref().unwrap();
    assert_eq!((tool.task_id.as_str(), tool.can_stop, tool.can_background), ("task-7", true, true));
    assert_eq!(window.items[1].spec.as_ref().and_then(|s| s.detail.clone()), Some(Detail::Notice(notice)));
}
