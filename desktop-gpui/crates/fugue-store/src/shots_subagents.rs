//! Sample subagent stores and transcripts for FUG-555 offscreen screenshots.
//! Compiled only with `--features shots`.

use fugue_hostlink::pb::transcript::{
    TranscriptGroupEntry, TranscriptMessageText, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec, TranscriptWorkGroup,
};
use fugue_hostlink::{RowsWindow, SubagentAvatar, SubagentList, SubagentNowBar, SubagentRowsPage, SubagentRun, SubagentWording};
use gpui::{AppContext as _, Entity};

use crate::subagents_store::SubagentsStore;
use crate::task_controls::TaskControls;
use crate::transcript::Transcript;

pub enum SubagentsScene {
    List,
    Detail,
    Empty,
    Locked,
}

fn wording() -> SubagentWording {
    SubagentWording {
        title: "Subagents".into(),
        back_label: "Subagents".into(),
        empty_title: "No subagents yet".into(),
        empty_description: "Subagents spawned by this session will appear here with their progress and transcript.".into(),
        prompt_label: "Prompt".into(),
        model_prefix: "Model".into(),
        final_report_label: "Final report".into(),
        empty_running_title: "Subagent is running".into(),
        empty_running_description: "Nested tool calls and output will appear here as the vendor reports them.".into(),
        empty_idle_title: "No transcript steps recorded".into(),
        empty_idle_description: "This vendor did not report nested steps or text output for this subagent.".into(),
        running_label: "Running".into(),
        background_label: "In background".into(),
        stop_label: "Stop".into(),
        jump_to_latest_label: "Jump to latest".into(),
    }
}

fn sample_list() -> SubagentList {
    SubagentList {
        runs: vec![
            SubagentRun {
                id: "sub-1".into(),
                task_id: "task-sub-1".into(),
                title: "Audit hostlink allowlist caps".into(),
                prompt: "Check every RPC allowlist row in allowlist.rs against proto/.".into(),
                phase: "running".into(),
                status_line: "Running · 3 steps · 14s".into(),
                danger: false,
                step_count: 3,
                duration_millis: 14_000,
                phase_label: "Running".into(),
                avatar: SubagentAvatar { initial: "A".into(), tint: 0, status: "active".into() },
                now: Some(SubagentNowBar {
                    mode: "step".into(),
                    warning: false,
                    label: "Searching".into(),
                    object: "desktop-gpui/crates/fugue-hostlink/src/allowlist.rs".into(),
                    more: 2,
                    tooltip: "Searching desktop-gpui/crates/fugue-hostlink/src/allowlist.rs".into(),
                    more_label: "+2 running".into(),
                }),
                ..Default::default()
            },
            SubagentRun {
                id: "sub-2".into(),
                task_id: String::new(),
                title: "Run clippy on workspace".into(),
                phase: "failed".into(),
                status_line: "Failed · exit status 101".into(),
                danger: true,
                step_count: 2,
                duration_millis: 9_200,
                phase_label: "Failed".into(),
                avatar: SubagentAvatar { initial: "R".into(), tint: 2, status: "danger".into() },
                ..Default::default()
            },
            SubagentRun {
                id: "sub-3".into(),
                task_id: String::new(),
                title: "Summarize Electron SubagentsSlot".into(),
                phase: "finished".into(),
                status_line: "Finished · 5 steps · 22s".into(),
                danger: false,
                step_count: 5,
                duration_millis: 22_000,
                phase_label: "Finished".into(),
                avatar: SubagentAvatar { initial: "S".into(), tint: 1, status: "none".into() },
                ..Default::default()
            },
            SubagentRun {
                id: "sub-4".into(),
                task_id: String::new(),
                title: "Check vault lock gating".into(),
                phase: "finished".into(),
                status_line: "Finished · 2 steps · 6s".into(),
                danger: false,
                step_count: 2,
                duration_millis: 6_000,
                phase_label: "Finished".into(),
                avatar: SubagentAvatar { initial: "C".into(), tint: 3, status: "none".into() },
                ..Default::default()
            },
        ],
        total: 4,
        active_count: 1,
        failed_count: 1,
        headline: "4 subagents · 1 running · 1 failed".into(),
        tooltip: "4 subagents: 1 running, 1 failed, 2 finished".into(),
        aria_label: "Subagents: 4 total, 1 running, 1 failed".into(),
        overflow: 1,
        overflow_label: "+1".into(),
        wording: wording(),
    }
}

fn sample_detail_page() -> SubagentRowsPage {
    SubagentRowsPage {
        rows: vec![
            TranscriptRowRecord {
                key: "prompt:sub-1".into(),
                r#type: "prompt".into(),
                text: "Check every RPC allowlist row in allowlist.rs against proto/ and report any mismatch.".into(),
                ..Default::default()
            },
            TranscriptRowRecord {
                key: "model:sub-1".into(),
                r#type: "model".into(),
                label: "claude-sonnet-4".into(),
                ..Default::default()
            },
            TranscriptRowRecord {
                key: "work:sub-1".into(),
                r#type: "work".into(),
                group: Some(TranscriptWorkGroup {
                    item_ids: vec!["s-item-1".into(), "s-item-2".into()],
                    header: "Worked for 14s".into(),
                    running: true,
                    open_by_default: true,
                    entries: vec![
                        TranscriptGroupEntry { key: "e1".into(), item_id: "s-item-1".into(), ..Default::default() },
                        TranscriptGroupEntry { key: "e2".into(), item_id: "s-item-2".into(), ..Default::default() },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            },
            TranscriptRowRecord {
                key: "msg:sub-1".into(),
                r#type: "assistant".into(),
                item_id: "s-msg-1".into(),
                ..Default::default()
            },
            TranscriptRowRecord {
                key: "live:sub-1".into(),
                r#type: "live".into(),
                active: true,
                ..Default::default()
            },
        ],
        items: vec![
            TranscriptRowItem {
                item_id: "s-item-1".into(),
                revision: 1,
                sequence: 1,
                spec: Some(TranscriptRowSpec {
                    verb: "read".into(),
                    label: "Read".into(),
                    path: "desktop-gpui/crates/fugue-hostlink/src/allowlist.rs".into(),
                    object: "desktop-gpui/crates/fugue-hostlink/src/allowlist.rs".into(),
                    result: "237 lines".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            TranscriptRowItem {
                item_id: "s-item-2".into(),
                revision: 1,
                sequence: 2,
                spec: Some(TranscriptRowSpec {
                    verb: "searched".into(),
                    label: "Searching".into(),
                    query: "TranscriptSubagent".into(),
                    object: "TranscriptSubagent".into(),
                    running: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            TranscriptRowItem {
                item_id: "s-msg-1".into(),
                revision: 1,
                sequence: 3,
                spec: Some(TranscriptRowSpec::default()),
                message: Some(TranscriptMessageText {
                    text: "Both `TranscriptSubagents` and `TranscriptSubagentRows` match their unary declarations in `proto/fugue/transcript/v1/transcript.proto`.".into(),
                    ..Default::default()
                }),
            },
        ],
        has_more: true,
        next_before_sequence: 10,
        wording: wording(),
    }
}

pub fn subagents_store_scene(scene: SubagentsScene, cx: &mut gpui::App) -> (Entity<SubagentsStore>, Entity<Transcript>) {
    let store = cx.new(|cx| SubagentsStore::demo("shot-subagents".into(), cx));
    let tr = cx.new(|cx| Transcript::live(fugue_hostlink::Handle::closed(), cx));
    let tc = TaskControls { enabled: true, background_label: "Background".into(), stop_label: "Stop".into() };
    store.update(cx, |s, cx| match scene {
        SubagentsScene::List => s.seed("shot-subagents", sample_list(), false, tc, cx),
        SubagentsScene::Detail => {
            s.seed("shot-subagents", sample_list(), false, tc, cx);
            s.seed_detail("sub-1", sample_detail_page(), cx);
        }
        SubagentsScene::Empty => {
            s.seed("shot-subagents", SubagentList { wording: wording(), ..Default::default() }, false, tc, cx);
        }
        SubagentsScene::Locked => {
            s.seed("shot-subagents", sample_list(), true, tc, cx);
        }
    });
    (store, tr)
}

/// Main transcript with a subagent line folding 3 nested actions behind the host's `"3 nested actions"`.
pub fn subagents_fold_transcript(cx: &mut gpui::App) -> Entity<Transcript> {
    let model = cx.new(|cx| Transcript::live(fugue_hostlink::Handle::closed(), cx));
    let window = RowsWindow {
        rows: vec![TranscriptRowRecord {
            key: "work:sub-main".into(),
            r#type: "work".into(),
            group: Some(TranscriptWorkGroup {
                item_ids: vec!["main-sub".into(), "nested-1".into(), "nested-2".into(), "nested-3".into()],
                header: "Worked for 18s".into(),
                open_by_default: true,
                entries: vec![TranscriptGroupEntry {
                    key: "entry-sub".into(),
                    item_id: "main-sub".into(),
                    child_item_ids: vec!["nested-1".into(), "nested-2".into(), "nested-3".into()],
                    nested_label: "3 nested actions".into(),
                    nested_open_by_default: false,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        }],
        items: vec![
            TranscriptRowItem {
                item_id: "main-sub".into(),
                revision: 1,
                sequence: 1,
                spec: Some(TranscriptRowSpec {
                    verb: "subagent".into(),
                    label: "Subagent".into(),
                    object: "Audit hostlink allowlist caps".into(),
                    status_line: "Finished · 18s".into(),
                    tally: 3,
                    ..Default::default()
                }),
                ..Default::default()
            },
            TranscriptRowItem {
                item_id: "nested-1".into(),
                revision: 1,
                sequence: 2,
                spec: Some(TranscriptRowSpec {
                    verb: "read".into(),
                    label: "Read".into(),
                    object: "allowlist.rs".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            TranscriptRowItem {
                item_id: "nested-2".into(),
                revision: 1,
                sequence: 3,
                spec: Some(TranscriptRowSpec {
                    verb: "searched".into(),
                    label: "Searched".into(),
                    object: "TranscriptSubagent".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            TranscriptRowItem {
                item_id: "nested-3".into(),
                revision: 1,
                sequence: 4,
                spec: Some(TranscriptRowSpec {
                    verb: "ran".into(),
                    label: "Ran".into(),
                    object: "task arch".into(),
                    result: "ok".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ],
        has_more: false,
        next_before_sequence: 0,
        sequence: 4,
        start_sequence: 1,
        end_sequence: 4,
        partial_turn: false,
    };
    model.update(cx, |t, cx| t.seed("shot-subagents-fold", window, cx));
    model
}
