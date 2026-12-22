//! Unit tests for task controls gating, in-flight dedup, session switch, and vault-lock refusal (FUG-556).

use fugue_hostlink::pb::transcript::{TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec};
use fugue_hostlink::{ComposerCommand, RowsWindow, Write};

use crate::rows_model::{Read, RowsState};
use crate::task_controls::TaskControls;

fn seed_state(session_id: &str, can_background: bool, can_stop: bool, task_id: &str) -> RowsState {
    let mut state = RowsState::default();
    let step = state.select(Some(session_id.into()));
    let tag = step
        .reads
        .iter()
        .find_map(|r| if let Read::Rows { tag, .. } = r { Some(*tag) } else { None })
        .unwrap_or(0);
    assert!(tag > 0);
    let window = RowsWindow {
        rows: vec![TranscriptRowRecord { key: "tool-1".into(), r#type: "work".into(), item_id: "tool-1".into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: "tool-1".into(),
            revision: 1,
            sequence: 1,
            spec: Some(TranscriptRowSpec {
                verb: "ran".into(),
                label: "Running".into(),
                running: true,
                task_id: task_id.into(),
                can_stop,
                can_background,
                ..Default::default()
            }),
            message: None,
        }],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    };
    state.on_window(session_id, tag, Ok(Box::new(window)));
    state
}

fn enabled_controls() -> TaskControls {
    TaskControls { enabled: true, background_label: "Background".into(), stop_label: "Stop".into() }
}

#[test]
fn capability_gating_blocks_background_and_stop_when_disabled() {
    let mut state = seed_state("s1", true, true, "task-1");
    assert!(state.request_background_task("tool-1", "c1".into()).is_none());
    assert!(state.request_stop_task("task-1", "c2".into()).is_none());
    // Session interrupt for stoppable notices is independent of background_task_control.
    assert!(matches!(state.request_interrupt_session("c3".into()), Some(ComposerCommand::Interrupt { .. })));
}

#[test]
fn row_flags_and_task_id_gate_controls() {
    let mut no_bg = seed_state("s1", false, true, "task-1");
    no_bg.set_task_controls(enabled_controls());
    assert!(no_bg.request_background_task("tool-1", "c1".into()).is_none());
    assert!(matches!(no_bg.request_stop_task("task-1", "c2".into()), Some(ComposerCommand::StopTask { .. })));

    let mut no_stop = seed_state("s1", true, false, "task-1");
    no_stop.set_task_controls(enabled_controls());
    assert!(no_stop.request_stop_task("task-1", "c1".into()).is_none());
    assert!(matches!(no_stop.request_background_task("tool-1", "c2".into()), Some(ComposerCommand::BackgroundTask { .. })));

    let mut empty_task_id = seed_state("s1", true, true, "");
    empty_task_id.set_task_controls(enabled_controls());
    assert!(empty_task_id.request_stop_task("", "c1".into()).is_none());
    assert!(empty_task_id.request_stop_task("unknown", "c2".into()).is_none());
}

#[test]
fn inflight_dedup_and_completion_reset() {
    let mut state = seed_state("s1", true, true, "task-1");
    state.set_task_controls(enabled_controls());

    assert!(matches!(state.request_background_task("tool-1", "c1".into()), Some(ComposerCommand::BackgroundTask { .. })));
    assert!(state.background_pending());
    assert!(state.request_background_task("tool-1", "c2".into()).is_none());
    assert!(state.on_task_control_written(Write::BackgroundTask));
    assert!(!state.background_pending());
    assert!(state.request_background_task("tool-1", "c3".into()).is_some());

    assert!(matches!(state.request_stop_task("task-1", "c4".into()), Some(ComposerCommand::StopTask { .. })));
    assert!(state.stop_pending());
    assert!(state.request_stop_task("task-1", "c5".into()).is_none());
    assert!(state.on_task_control_written(Write::StopTask));
    assert!(!state.stop_pending());

    assert!(matches!(state.request_interrupt_session("c6".into()), Some(ComposerCommand::Interrupt { .. })));
    assert!(state.interrupt_pending());
    assert!(state.request_interrupt_session("c7".into()).is_none());
    assert!(state.on_task_control_written(Write::Interrupt));
    assert!(!state.interrupt_pending());
}

#[test]
fn vault_lock_and_session_switch_refuse_and_clear_inflight() {
    let mut state = seed_state("s1", true, true, "task-1");
    state.set_task_controls(enabled_controls());

    assert!(state.request_background_task("tool-1", "c1".into()).is_some());
    assert!(state.request_stop_task("task-1", "c2".into()).is_some());
    assert!(state.request_interrupt_session("c3".into()).is_some());

    state.set_locked(true);
    assert!(!state.background_pending());
    assert!(!state.stop_pending());
    assert!(!state.interrupt_pending());
    assert!(state.request_background_task("tool-1", "c4".into()).is_none());
    assert!(state.request_stop_task("task-1", "c5".into()).is_none());
    assert!(state.request_interrupt_session("c6".into()).is_none());

    state.set_locked(false);
    assert!(state.request_background_task("tool-1", "c7".into()).is_some());
    let _ = state.select(Some("s2".into()));
    assert!(!state.background_pending());
    assert!(!state.task_controls().enabled);
}
