//! The shimmer asks for frames only while words shimmer (FUG-706, UK-E17): none while the turn waits for the user,
//! the host is away or motion is reduced. The test platform draws no frame by itself, so `simulate_next_frame` says
//! how many were asked for.

use fugue_module_session::TranscriptView;
use fugue_store::{LiveTurn, SessionStore, Transcript};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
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
        let transcript = cx.new(|cx| Transcript::demo_host_rows(sample_data::ACTIVE_SESSION_ID, cx));
        let approvals = store.read(cx).approvals().clone();
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(700.0)));
    let transcript = shown.unwrap();
    let turn = LiveTurn { label: "Requesting\u{2026}".into(), tokens: String::new() };
    transcript.update(cx, |t, cx| t.set_live_turn(Some(turn), cx));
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

#[gpui::test]
fn a_running_turn_keeps_asking_for_frames_until_it_waits_or_the_host_is_away(cx: &mut TestAppContext) {
    let (transcript, cx) = open(false, cx);
    assert!(frames(cx) > 0, "the live line does not shimmer");
    assert!(frames(cx) > 0, "the sweep stopped");
    transcript.update(cx, |t, cx| t.set_awaiting_user(true, cx));
    frames(cx);
    assert_eq!(frames(cx), 0, "frames while the turn waits for the user");
    transcript.update(cx, |t, cx| t.set_awaiting_user(false, cx));
    assert!(frames(cx) > 0);
    transcript.update(cx, |t, cx| t.set_offline(true, cx));
    frames(cx);
    assert_eq!(frames(cx), 0, "frames while the host is away");
}

#[gpui::test]
fn reduced_motion_asks_for_no_frame(cx: &mut TestAppContext) {
    let (_, cx) = open(true, cx);
    frames(cx);
    assert_eq!(frames(cx), 0);
}
