//! What the views draw of the shimmer (FUG-706): a thought, a compaction and a work header sweep, and a pending request
//! keeps both views still. A sweep shows as frames asked for.

use fugue_store::{
    ApprovalsStore, LiveTurn, RowDetail, Shimmer, SubagentRowsPage, SubagentWording, SubagentsStore, Transcript, TranscriptCompactedRow,
    TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec, TranscriptWorkGroup,
};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::{SubagentsSlotView, TranscriptView};

const SESSION: &str = "s1";

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(false);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        crate::install_composer(cx);
    });
}

fn frames(cx: &mut VisualTestContext) -> usize {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.simulate_next_frame(cx);
    });
    cx.run_until_parked();
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    asked
}

fn run_view(cx: &mut TestAppContext) -> (Entity<SubagentsStore>, Entity<ApprovalsStore>, &mut VisualTestContext) {
    setup(cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        shown = Some((store.clone(), approvals.clone()));
        Root::new(
            cx.new(|cx| SubagentsSlotView::new(store, transcript, approvals, |_, _| {}, std::sync::Arc::new(|_, _| {}), |_, _, _| {}, cx)),
            window,
            cx,
        )
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(500.0)));
    let (store, approvals) = shown.unwrap();
    (store, approvals, cx)
}

fn show(store: &Entity<SubagentsStore>, row: TranscriptRowRecord, items: Vec<TranscriptRowItem>, cx: &mut VisualTestContext) {
    let wording = SubagentWording { running_label: "Working\u{2026}".into(), ..Default::default() };
    let page = SubagentRowsPage { rows: vec![row], items, has_more: false, next_before_sequence: 0, wording };
    store.update(cx, |store, cx| store.seed_detail("demo-sub-1", page, cx));
}

fn row(kind: &str) -> TranscriptRowRecord {
    TranscriptRowRecord { key: "r".into(), item_id: "r".into(), r#type: kind.into(), ..Default::default() }
}

fn item(running: bool, detail: Option<RowDetail>) -> TranscriptRowItem {
    let spec = TranscriptRowSpec { label: "Thinking".into(), running, detail, ..Default::default() };
    TranscriptRowItem { item_id: "r".into(), revision: 1, sequence: 1, spec: Some(spec), message: None }
}

fn sweeps(row: TranscriptRowRecord, items: Vec<TranscriptRowItem>, cx: &mut TestAppContext) {
    let (store, _, cx) = run_view(cx);
    frames(cx);
    show(&store, row, items, cx);
    assert!(frames(cx) > 0, "no sweep");
}

#[gpui::test]
fn a_thought_being_written_sweeps(cx: &mut TestAppContext) {
    sweeps(row("reasoning"), vec![item(true, None)], cx);
}

#[gpui::test]
fn a_running_compaction_sweeps(cx: &mut TestAppContext) {
    let compacted = TranscriptCompactedRow { phase: "running".into(), ..Default::default() };
    sweeps(row("compaction"), vec![item(false, Some(RowDetail::Compacted(compacted)))], cx);
}

#[gpui::test]
fn a_running_work_header_sweeps(cx: &mut TestAppContext) {
    let group = TranscriptWorkGroup { running: true, header: "Running".into(), ..Default::default() };
    sweeps(TranscriptRowRecord { group: Some(group), ..row("work") }, Vec::new(), cx);
}

#[gpui::test]
fn a_pending_request_keeps_a_runs_words_still(cx: &mut TestAppContext) {
    let (store, approvals, cx) = run_view(cx);
    approvals.update(cx, |approvals, cx| approvals.seed_pending(SESSION, cx));
    show(&store, TranscriptRowRecord { active: true, ..row("empty") }, Vec::new(), cx);
    frames(cx);
    assert_eq!(frames(cx), 0);
}

#[gpui::test]
fn a_pending_request_keeps_the_transcript_still(cx: &mut TestAppContext) {
    setup(cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows("another", cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        shown = Some((transcript.clone(), approvals.clone()));
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(700.0)));
    let (transcript, approvals) = shown.unwrap();
    let turn = LiveTurn { label: "Requesting\u{2026}".into(), tokens: String::new() };
    transcript.update(cx, |t, cx| {
        t.report_rows(SESSION, vec![TranscriptRowRecord { unanswered: true, ..row("user") }], Vec::new(), cx);
        t.set_live_turn(Some(turn), cx);
    });
    assert_eq!(transcript.read_with(cx, |t, _| t.shimmer(false)), Shimmer::Words);
    assert!(frames(cx) > 0, "the waiting words do not sweep");
    approvals.update(cx, |approvals, cx| approvals.seed_pending(SESSION, cx));
    // The request's card arrives with its own motion; past that and a whole cycle nothing is left to ask for a frame.
    frames(cx);
    cx.executor().advance_clock(std::time::Duration::from_secs(4));
    frames(cx);
    assert_eq!(frames(cx), 0);
}
