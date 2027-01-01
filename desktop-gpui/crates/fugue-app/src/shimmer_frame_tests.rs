//! The shimmer asks for frames only while a sweep runs (FUG-706, UK-E17): 1.2 s of every 4 s, and none while the turn
//! waits for the user, the host is away or motion is reduced. The test platform draws no frame by itself, so `simulate_next_frame` says
//! how many were asked for.

use std::time::Duration;

use fugue_module_session::{SubagentsSlotView, TranscriptView};
use fugue_store::{
    ApprovalsStore, LiveTurn, SessionStore, SubagentRowsPage, SubagentWording, SubagentsStore, Transcript, TranscriptRowRecord,
};
use gpui::prelude::*;
use gpui::{Context, Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::sample_data;

fn open(reduced: bool, cx: &mut TestAppContext) -> (Entity<Transcript>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(reduced);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        fugue_module_session::install_composer(cx);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let transcript = cx.new(|cx| Transcript::demo_host_rows("another", cx));
        let approvals = store.read(cx).approvals().clone();
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(700.0)));
    let transcript = shown.unwrap();
    let turn = LiveTurn { label: "Requesting\u{2026}".into(), tokens: String::new() };
    // A message was sent and nothing answers it yet: the host's words stand under it.
    let sent = TranscriptRowRecord { key: "u".into(), r#type: "user".into(), current_turn: true, unanswered: true, ..Default::default() };
    transcript.update(cx, |t, cx| {
        t.report_rows(sample_data::ACTIVE_SESSION_ID, vec![sent], Vec::new(), cx);
        t.set_live_turn(Some(turn), cx);
    });
    (transcript, cx)
}

/// How many callbacks waited for the next frame after the view settled.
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

fn turn(label: &str) -> Option<LiveTurn> {
    Some(LiveTurn { label: label.into(), tokens: String::new() })
}

fn wait(millis: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
}

#[gpui::test]
fn frames_are_asked_during_a_sweep_and_not_in_the_rest_after_it(cx: &mut TestAppContext) {
    let (transcript, cx) = open(false, cx);
    assert!(frames(cx) > 0, "the waiting words do not sweep");
    assert!(frames(cx) > 0, "the sweep stopped");
    wait(1300, cx);
    frames(cx);
    assert_eq!(frames(cx), 0, "frames in the rest");
    transcript.update(cx, |t, cx| t.set_live_turn(turn("Compacting\u{2026}"), cx));
    frames(cx);
    assert_eq!(frames(cx), 0, "new words started a sweep");
    wait(2800, cx);
    assert!(frames(cx) > 0, "no sweep four seconds after the first");
}

#[gpui::test]
fn no_frame_is_asked_while_the_turn_waits_or_the_host_is_away(cx: &mut TestAppContext) {
    let (transcript, cx) = open(false, cx);
    let waiting: fn(&mut Transcript, bool, &mut Context<Transcript>) = |t, waits, cx| t.set_turn(waits, false, cx);
    for hush in [waiting, Transcript::set_offline] {
        assert!(frames(cx) > 0, "no sweep at once");
        transcript.update(cx, |t, cx| hush(t, true, cx));
        frames(cx);
        for _ in 0..3 {
            assert_eq!(frames(cx), 0, "frames while hushed");
            wait(4000, cx);
        }
        transcript.update(cx, |t, cx| hush(t, false, cx));
    }
    assert!(frames(cx) > 0, "no sweep at once when the hush ends");
}

#[gpui::test]
fn reduced_motion_asks_for_no_frame(cx: &mut TestAppContext) {
    let (_, cx) = open(true, cx);
    for _ in 0..3 {
        frames(cx);
        assert_eq!(frames(cx), 0);
        wait(4000, cx);
    }
}

#[gpui::test]
fn a_run_with_no_step_sweeps_by_the_same_rhythm(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(false);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(sample_data::ACTIVE_SESSION_ID, cx));
        let store = cx.new(|cx| SubagentsStore::demo(sample_data::ACTIVE_SESSION_ID.into(), cx));
        shown = Some(store.clone());
        let approvals = cx.new(|_| ApprovalsStore::new(None));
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
    let store = shown.unwrap();
    frames(cx);
    assert_eq!(frames(cx), 0, "the list of runs shimmers");
    let row = TranscriptRowRecord { key: "e".into(), r#type: "empty".into(), active: true, ..Default::default() };
    let wording = SubagentWording { empty_running_title: "Subagent is running".into(), ..Default::default() };
    let page = SubagentRowsPage { rows: vec![row], items: Vec::new(), has_more: false, next_before_sequence: 0, wording };
    store.update(cx, |store, cx| store.seed_detail("demo-sub-1", page, cx));
    assert!(frames(cx) > 0, "the run's words do not sweep");
    wait(1300, cx);
    frames(cx);
    assert_eq!(frames(cx), 0, "frames in the rest");
    wait(2800, cx);
    assert!(frames(cx) > 0, "no second sweep");
}
