use super::*;
use crate::pb::transcript::TranscriptMessageText;

#[test]
fn subagent_list_converts_wording_and_runs_and_enforces_caps() {
    let pb = TranscriptSubagentsResponse {
        runs: vec![TranscriptSubagentRun {
            id: "sub-1".into(),
            task_id: "task-1".into(),
            title: "Search codebase".into(),
            prompt: "Find allowlist".into(),
            output: String::new(),
            phase: "running".into(),
            status_line: "Running step 2".into(),
            danger: false,
            step_count: 2,
            duration_millis: 1200,
            active_tool: "Grep".into(),
            background: false,
            running_step_ids: vec!["s1".into()],
            child_item_ids: vec!["c1".into()],
            now: Some(TranscriptNowBar {
                mode: "step".into(),
                warning: false,
                label: "Searching".into(),
                object: "allowlist.rs".into(),
                more: 1,
                tooltip: "Searching allowlist.rs".into(),
                more_label: "+1 running".into(),
            }),
            avatar: Some(TranscriptSubagentAvatar { initial: "S".into(), tint: 1, status: "active".into() }),
            phase_label: "Running".into(),
            agent_label: "Claude Haiku 5.5".into(),
        }],
        total: 1,
        active_count: 1,
        failed_count: 0,
        headline: "1 running".into(),
        tooltip: "1 subagent running".into(),
        aria_label: "Subagents: 1 running".into(),
        overflow: 0,
        overflow_label: String::new(),
        wording: Some(TranscriptSubagentWording {
            title: "Subagents".into(),
            back_label: "Subagents".into(),
            empty_title: "No subagents yet".into(),
            stop_label: "Stop".into(),
            jump_to_latest_label: "Jump to latest".into(),
            ..Default::default()
        }),
    };
    let list = SubagentList::try_from(pb).unwrap();
    assert_eq!(list.runs.len(), 1);
    assert!(list.runs[0].is_active());
    assert_eq!(list.runs[0].agent_label, "Claude Haiku 5.5");
    assert_eq!(list.wording.back_label, "Subagents");
    assert_eq!(list.runs[0].now.as_ref().unwrap().more_label, "+1 running");

    let too_many = TranscriptSubagentsResponse {
        runs: (0..=MAX_SUBAGENT_RUNS).map(|i| TranscriptSubagentRun { id: format!("r{i}"), ..Default::default() }).collect(),
        ..Default::default()
    };
    assert!(SubagentList::try_from(too_many).is_err());

    let bad_id = TranscriptSubagentsResponse {
        runs: vec![TranscriptSubagentRun { id: "x".repeat(MAX_ID_BYTES + 1), ..Default::default() }],
        ..Default::default()
    };
    assert!(SubagentList::try_from(bad_id).is_err());
}

#[test]
fn subagent_rows_page_enforces_caps_and_negative_cursor() {
    let pb = TranscriptSubagentRowsResponse {
        rows: vec![TranscriptRowRecord { key: "k1".into(), r#type: "prompt".into(), text: "Hello".into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: "i1".into(),
            message: Some(TranscriptMessageText { text: "ok".into(), ..Default::default() }),
            ..Default::default()
        }],
        has_more: true,
        next_before_sequence: -5,
        wording: Some(TranscriptSubagentWording { prompt_label: "Prompt".into(), ..Default::default() }),
    };
    let page = SubagentRowsPage::try_from(pb).unwrap();
    assert!(page.has_more);
    assert_eq!(page.next_before_sequence, 0);
    assert_eq!(page.wording.prompt_label, "Prompt");

    let too_big_text = TranscriptSubagentRowsResponse {
        items: vec![TranscriptRowItem {
            item_id: "i1".into(),
            message: Some(TranscriptMessageText { text: "a".repeat(MAX_TEXT_BYTES + 1), ..Default::default() }),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(SubagentRowsPage::try_from(too_big_text).is_err());
}

#[test]
fn clear_content_wipes_sensitive_fields() {
    let mut run = SubagentRun {
        id: "r1".into(),
        prompt: "secret prompt".into(),
        output: "secret output".into(),
        active_tool: "Bash".into(),
        now: Some(SubagentNowBar { label: "Running".into(), object: "secret cmd".into(), ..Default::default() }),
        ..Default::default()
    };
    run.clear_content();
    assert!(run.prompt.is_empty());
    assert!(run.output.is_empty());
    assert!(run.active_tool.is_empty());
    assert!(run.now.is_none());
}

#[test]
fn requests_refuse_long_ids_and_overflow_sequence() {
    assert!(list_request(&"a".repeat(MAX_ID_BYTES + 1)).is_err());
    assert!(rows_request("s", "r", u64::MAX).is_err());
    assert!(rows_request("s", &"r".repeat(MAX_ID_BYTES + 1), 0).is_err());
    assert!(rows_request("s", "r", 42).is_ok());
}
