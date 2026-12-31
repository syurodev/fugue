use super::*;
use crate::detail_model::DetailState;
use crate::image_cache::ImageState;
use crate::rows_model::Read;
use fugue_hostlink::pb::transcript::{TranscriptMessageText, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec};
use fugue_hostlink::{ComposerCommand, ImagePayload, ItemDetail, RowsUpdate, SubagentNowBar, SubagentRun, SubagentWording, Write};

fn sample_run(id: &str, phase: &str, task_id: &str, prompt: &str, output: &str) -> SubagentRun {
    SubagentRun {
        id: id.into(),
        task_id: task_id.into(),
        title: format!("Run {id}"),
        prompt: prompt.into(),
        output: output.into(),
        phase: phase.into(),
        status_line: format!("Status {phase}"),
        danger: phase == "failed",
        now: (phase == "running").then(|| SubagentNowBar {
            mode: "step".into(),
            label: "Running".into(),
            object: "cargo test".into(),
            more: 1,
            more_label: "+1 running".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn sample_list(runs: Vec<SubagentRun>) -> SubagentList {
    SubagentList {
        total: runs.len() as i64,
        runs,
        wording: SubagentWording {
            title: "Subagents".into(),
            back_label: "Back to subagents".into(),
            empty_title: "No subagents".into(),
            stop_label: "Stop".into(),
            jump_to_latest_label: "Jump to latest".into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn ordering_puts_active_runs_before_finished() {
    let mut state = SubagentsState::default();
    let list = sample_list(vec![
        sample_run("done-new", "finished", "", "", ""),
        sample_run("active-bg", "background", "t1", "", ""),
        sample_run("failed", "failed", "", "", ""),
        sample_run("active-fg", "running", "t2", "", ""),
    ]);
    state.seed("s1", list, false, TaskControls::default());
    let ids: Vec<&str> = state.ordered_runs().into_iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, vec!["active-bg", "active-fg", "done-new", "failed"]);
}

#[test]
fn stop_guard_checks_capability_running_task_id_lock_and_inflight() {
    let mut state = SubagentsState::default();
    let list = sample_list(vec![
        sample_run("r-ok", "running", "task-1", "", ""),
        sample_run("r-no-task", "running", "", "", ""),
        sample_run("r-done", "finished", "task-2", "", ""),
    ]);
    // Capability disabled -> cannot stop.
    state.seed("s1", list.clone(), false, TaskControls { enabled: false, ..Default::default() });
    let _ = state.open_run("r-ok".into());
    assert!(!state.can_stop_selected());
    assert!(state.request_stop_selected("c1".into()).is_none());

    // Capability enabled, running, non-empty task_id -> can stop once.
    state.set_task_controls(TaskControls { enabled: true, stop_label: "Stop".into(), ..Default::default() });
    assert!(state.can_stop_selected());
    let cmd = state.request_stop_selected("c2".into());
    assert!(matches!(cmd, Some(ComposerCommand::StopTask { task_id, .. }) if task_id == "task-1"));
    assert!(!state.can_stop_selected());
    assert!(state.on_task_control_written(Write::StopTask));
    assert!(state.can_stop_selected());

    // Empty task_id -> cannot stop.
    let _ = state.open_run("r-no-task".into());
    assert!(!state.can_stop_selected());

    // Finished run -> cannot stop.
    let _ = state.open_run("r-done".into());
    assert!(!state.can_stop_selected());

    // Locked vault -> cannot stop.
    let _ = state.open_run("r-ok".into());
    state.set_vault_locked(true);
    assert!(!state.can_stop_selected());
}

#[test]
fn vault_lock_wipes_prompts_outputs_now_bar_and_detail_rows() {
    let mut state = SubagentsState::default();
    let list = sample_list(vec![sample_run("r1", "running", "t1", "secret prompt", "secret report")]);
    state.seed("s1", list, false, TaskControls::default());
    let _ = state.seed_detail(
        "r1",
        SubagentRowsPage {
            rows: vec![TranscriptRowRecord { key: "k1".into(), r#type: "assistant".into(), item_id: "i1".into(), ..Default::default() }],
            items: vec![TranscriptRowItem {
                item_id: "i1".into(),
                revision: 1,
                sequence: 1,
                spec: Some(TranscriptRowSpec::default()),
                message: Some(TranscriptMessageText { text: "secret message".into(), ..Default::default() }),
            }],
            ..Default::default()
        },
    );
    assert!(!state.detail_rows().rows().is_empty());

    state.set_vault_locked(true);
    assert!(state.locked());
    let run = state.selected_run().unwrap();
    assert!(run.prompt.is_empty());
    assert!(run.output.is_empty());
    assert!(run.now.is_none());
    assert!(state.detail_rows().rows().is_empty());
}

#[test]
fn an_unlock_reads_the_list_and_the_open_run_again() {
    let mut state = SubagentsState::default();
    state.seed("s1", sample_list(vec![sample_run("r1", "completed", "t1", "prompt", "report")]), false, TaskControls::default());
    let [SubagentsRead::Rows { tag, .. }] = state.open_run("r1".into())[..] else { panic!("one rows read") };
    let _ = state.on_rows("s1", "r1", 0, tag, Ok(Box::default()));
    assert!(state.set_vault_locked(true).is_empty());
    let reads = state.set_vault_locked(false);
    assert!(reads.iter().any(|r| matches!(r, SubagentsRead::List { .. })), "{reads:?}");
    assert!(reads.iter().any(|r| matches!(r, SubagentsRead::Rows { before_sequence: 0, .. })), "{reads:?}");
    assert!(state.set_vault_locked(false).is_empty(), "no second read while nothing changed");
}

#[test]
fn paging_prepends_older_rows_and_ignores_stale_tags() {
    let mut state = SubagentsState::default();
    let reads = state.select_session(Some("s1".into()));
    let list_tag = match &reads[0] {
        SubagentsRead::List { tag, .. } => *tag,
        _ => panic!("expected list read"),
    };
    // Stale tag is ignored.
    let _ = state.on_list("s1", list_tag + 99, Ok(Box::new(sample_list(vec![]))));
    assert_eq!(state.list_phase(), SubagentsPhase::Loading);

    let _ = state.on_list("s1", list_tag, Ok(Box::new(sample_list(vec![sample_run("r1", "running", "t1", "", "")]))));
    assert_eq!(state.list_phase(), SubagentsPhase::Ready);

    let detail_reads = state.open_run("r1".into());
    let (detail_tag, before) = match &detail_reads[0] {
        SubagentsRead::Rows { tag, before_sequence, .. } => (*tag, *before_sequence),
        _ => panic!("expected rows read"),
    };
    assert_eq!(before, 0);
    let _ = state.on_rows(
        "s1",
        "r1",
        0,
        detail_tag,
        Ok(Box::new(SubagentRowsPage {
            rows: vec![TranscriptRowRecord { key: "k2".into(), r#type: "work".into(), ..Default::default() }],
            has_more: true,
            next_before_sequence: 10,
            ..Default::default()
        })),
    );
    assert!(state.detail_has_more());

    let older_reads = state.request_older();
    let (older_tag, older_before) = match &older_reads[0] {
        SubagentsRead::Rows { tag, before_sequence, .. } => (*tag, *before_sequence),
        _ => panic!("expected older rows read"),
    };
    assert_eq!(older_before, 10);
    let (change, _) = state.on_rows(
        "s1",
        "r1",
        10,
        older_tag,
        Ok(Box::new(SubagentRowsPage {
            rows: vec![
                TranscriptRowRecord { key: "k1".into(), r#type: "prompt".into(), ..Default::default() },
                TranscriptRowRecord { key: "k2".into(), r#type: "work".into(), ..Default::default() },
            ],
            has_more: false,
            next_before_sequence: 0,
            ..Default::default()
        })),
    );
    assert_eq!(change.prepended, 1);
    let keys: Vec<&str> = state.detail_rows().rows().iter().map(|r| r.key.as_str()).collect();
    assert_eq!(keys, vec!["k1", "k2"]);
    assert!(!state.detail_has_more());
}

#[test]
fn transcript_event_marks_inflight_dirty_and_refreshes_once() {
    let mut state = SubagentsState::default();
    let first = state.select_session(Some("s1".into()));
    let tag1 = match &first[0] {
        SubagentsRead::List { tag, .. } => *tag,
        _ => panic!("expected list read"),
    };
    assert!(state.on_transcript_event().is_empty());
    let follow_up = state.on_list("s1", tag1, Ok(Box::new(sample_list(vec![]))));
    assert_eq!(follow_up.len(), 1);
}

#[test]
fn the_run_already_shown_keeps_its_rows_and_reads_nothing() {
    let mut state = SubagentsState::default();
    state.seed("s1", sample_list(vec![sample_run("r1", "running", "t1", "", "")]), false, TaskControls::default());
    let _ = state.seed_detail(
        "r1",
        SubagentRowsPage {
            rows: vec![TranscriptRowRecord { key: "k1".into(), r#type: "work".into(), ..Default::default() }],
            ..Default::default()
        },
    );
    assert!(state.shows("r1") && !state.shows("r2"));
    assert!(state.open_run("r1".into()).is_empty());
    assert_eq!(state.detail_rows().rows().len(), 1);
}

/// Opens run `r1` and answers its rows: one tool line `t1`.
fn open_with_tool_line(state: &mut SubagentsState) -> Vec<SubagentsRead> {
    let Some(SubagentsRead::Rows { tag, .. }) = state.open_run("r1".into()).into_iter().next() else { panic!("one rows read") };
    let spec = TranscriptRowSpec { opens: true, ..Default::default() };
    let item = TranscriptRowItem { item_id: "t1".into(), sequence: 1, revision: 1, spec: Some(spec), ..Default::default() };
    let row = TranscriptRowRecord { key: "k1".into(), item_id: "t1".into(), r#type: "tool".into(), ..Default::default() };
    let page = SubagentRowsPage { rows: vec![row], items: vec![item], ..Default::default() };
    state.on_rows("s1", "r1", 0, tag, Ok(Box::new(page))).1
}

/// A state whose run `r1` shows its tool line opened, the read of the detail sent.
fn with_opened_line() -> SubagentsState {
    let mut state = SubagentsState::default();
    state.seed("s1", sample_list(vec![sample_run("r1", "running", "t1", "", "")]), false, TaskControls::default());
    let _ = open_with_tool_line(&mut state);
    let _ = state.detail_rows_mut().toggle("tool:t1", false);
    let reads = state.detail_rows_mut().request_detail("t1", false);
    // `toggle` marks the line as loading itself; either way one read is awaited.
    let reads = if reads.is_empty() { vec![detail_read(false)] } else { reads };
    let _ = state.row_reads(reads);
    state
}

fn detail_read(full: bool) -> Read {
    Read::Detail { item_id: "t1".into(), full }
}

fn detail_answer(session: &str) -> RowsUpdate {
    let detail = ItemDetail {
        item_id: "t1".into(),
        revision: 1,
        content_locked: false,
        locked_note: String::new(),
        title: "output".into(),
        reason: String::new(),
        labels: Default::default(),
        cut: None,
        input: None,
        body: None,
    };
    RowsUpdate::Detail { session_id: session.into(), item_id: "t1".into(), full: false, result: Ok(Box::new(detail)) }
}

#[test]
fn a_run_opened_again_holds_nothing_of_before_and_reads_its_opened_line() {
    let mut state = with_opened_line();
    let update = detail_answer("s1");
    assert!(state.claims(&update));
    let _ = state.on_row_update(update);
    state.detail_rows_mut().set_image_scope("w".into(), "main".into());
    let reads = state.detail_rows_mut().request_local_image("t1", "a.png");
    assert!(!reads.is_empty());
    let image = ImagePayload { data: vec![1], media_type: "image/png".into(), width: 1, height: 1 };
    let _ = state.detail_rows_mut().on_local_image("s1", "w", "main", "a.png", Ok(image));
    assert!(matches!(state.detail_rows().detail("t1"), Some(DetailState::Loaded(_))));
    assert!(matches!(state.detail_rows().image_state_local("a.png"), ImageState::Loaded { .. }));

    state.back_to_list();
    assert_eq!(state.detail_rows().detail("t1"), None);
    assert!(matches!(state.detail_rows().image_state_local("a.png"), ImageState::Idle));

    let reads = open_with_tool_line(&mut state);
    let wanted = SubagentsRead::Row { session_id: "s1".into(), read: detail_read(false) };
    assert!(reads.contains(&wanted), "{reads:?}");
}

#[test]
fn an_answer_after_the_vault_locks_is_taken_and_dropped() {
    let mut state = with_opened_line();
    let _ = state.set_vault_locked(true);
    let update = detail_answer("s1");
    assert!(state.claims(&update), "it must not reach the transcript either");
    let (change, reads) = state.on_row_update(update);
    assert_eq!((change, reads), (Change::default(), Vec::new()));
    assert_eq!(state.detail_rows().detail("t1"), None);
}

#[test]
fn an_answer_for_another_session_is_not_claimed() {
    let mut state = with_opened_line();
    assert!(!state.claims(&detail_answer("s2")));
    assert!(state.claims(&detail_answer("s1")), "the read is still awaited");
}
