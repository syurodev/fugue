//! What a running turn writes comes in by opacity in the transcript itself: the new words of a reply, and the header of
//! a work group as it moves to its next step.

use std::time::Duration;

use fugue_module_session::TranscriptView;
use fugue_store::{SessionStore, Transcript, TranscriptRowRecord};
use gpui::prelude::*;
use gpui::{Context, Entity, TestAppContext, VisualTestContext, Window};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::sample_data;

const SESSION: &str = sample_data::ACTIVE_SESSION_ID;
const LAST_REPLY: &str = "a2";

/// The view under a parent that counts how often it is drawn: whatever repaints the transcript draws it again.
struct Counted {
    view: Entity<TranscriptView>,
    draws: usize,
}

impl Render for Counted {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.draws += 1;
        self.view.clone()
    }
}

/// The demo rows of `session` in the view. A test that reports rows of its own opens another session first: a report
/// for the session the demo already reads is not taken.
fn open<'a>(session: &str, cx: &'a mut TestAppContext) -> (Entity<Transcript>, Entity<Counted>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        fugue_module_session::install_composer(cx);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let transcript = cx.new(|cx| Transcript::demo_host_rows(session, cx));
        let approvals = store.read(cx).approvals().clone();
        let view = cx.new(|cx| TranscriptView::new(transcript.clone(), approvals, cx));
        let counted = cx.new(|_| Counted { view, draws: 0 });
        shown = Some((transcript, counted.clone()));
        Root::new(counted, window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(700.0)));
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let (transcript, counted) = shown.unwrap();
    (transcript, counted, cx)
}

fn wait(millis: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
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
fn the_new_words_of_a_reply_are_repainted_while_they_fade(cx: &mut TestAppContext) {
    let (transcript, counted, cx) = open(SESSION, cx);
    let write = |text: &str, cx: &mut VisualTestContext| {
        transcript.update(cx, |t, cx| t.demo_write(LAST_REPLY, text.to_owned(), cx));
        cx.run_until_parked();
    };
    write("A reply", cx);
    write("A reply that goes on", cx);
    let drawn = counted.read_with(cx, |counted, _| counted.draws);
    wait(40, cx);
    assert!(counted.read_with(cx, |counted, _| counted.draws) > drawn, "the new words do not fade");
}

#[gpui::test]
fn a_running_group_fades_in_the_step_it_moves_to(cx: &mut TestAppContext) {
    let (transcript, _, cx) = open("another", cx);
    let step = |header: &str, cx: &mut VisualTestContext| {
        let mut row = TranscriptRowRecord { key: "w".into(), r#type: "work".into(), ..Default::default() };
        let group = row.group.get_or_insert_with(Default::default);
        group.header = header.to_owned();
        group.running = true;
        transcript.update(cx, |t, cx| t.report_rows(SESSION, vec![row], Vec::new(), cx));
        cx.run_until_parked();
    };
    step("Read one.rs", cx);
    assert!(cx.debug_bounds("transcript-row:w").is_some(), "the group is not drawn");
    // Past the sweep that a new running header gets, so only the change of words is left to ask for frames.
    wait(1300, cx);
    frames(cx);
    assert_eq!(frames(cx), 0, "frames for a header that only stands");
    step("Read two.rs", cx);
    assert!(frames(cx) > 0, "the next step does not come in");
}

#[gpui::test]
fn a_thought_that_is_opened_pushes_what_is_below_it_down_a_step_at_a_time(cx: &mut TestAppContext) {
    let (transcript, _, cx) = open(SESSION, cx);
    let key = transcript.read_with(cx, |t, _| t.rows().unwrap().rows()[2].key.clone());
    let row: &'static str = Box::leak(format!("transcript-row:{key}").into_boxed_str());
    let top = |cx: &mut VisualTestContext| f32::from(cx.debug_bounds(row).unwrap().top());
    let frame = |millis: u64, cx: &mut VisualTestContext| {
        wait(millis, cx);
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    };
    // The list stands at its start, so a row that grows moves those under it.
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| s.scroll_to_item(0, cx));
    for _ in 0..40 {
        frame(20, cx);
    }
    let before = top(cx);
    transcript.update(cx, |t, cx| t.toggle_open("thought:t1", false, 1, cx));
    cx.run_until_parked();
    frame(0, cx);
    frame(60, cx);
    let part = top(cx);
    let text = |cx: &mut VisualTestContext| cx.debug_bounds("unfold-under:thought:t1").map(|b| f32::from(b.size.height));
    let partly = text(cx).unwrap();
    for _ in 0..40 {
        frame(20, cx);
    }
    let after = top(cx);
    assert!(after > before + 20.0, "the thought did not open: {before} {after}");
    assert!(part > before && part < after, "{part} is not between {before} and {after}");
    let whole = text(cx).unwrap();
    assert!(partly > 0.0 && partly < whole, "the text took its room at once: {partly} of {whole}");
}

#[gpui::test]
fn a_thought_that_is_closed_lets_what_is_below_it_up_a_step_at_a_time(cx: &mut TestAppContext) {
    let (transcript, _, cx) = open(SESSION, cx);
    let key = transcript.read_with(cx, |t, _| t.rows().unwrap().rows()[2].key.clone());
    let row: &'static str = Box::leak(format!("transcript-row:{key}").into_boxed_str());
    let top = |cx: &mut VisualTestContext| f32::from(cx.debug_bounds(row).unwrap().top());
    let frame = |millis: u64, cx: &mut VisualTestContext| {
        wait(millis, cx);
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    };
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..40 {
            frame(20, cx);
        }
    };
    let press = |cx: &mut VisualTestContext| {
        transcript.update(cx, |t, cx| t.toggle_open("thought:t1", false, 1, cx));
        cx.run_until_parked();
    };
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| s.scroll_to_item(0, cx));
    press(cx);
    settle(cx);
    let opened = top(cx);
    let text = |cx: &mut VisualTestContext| cx.debug_bounds("unfold-under:thought:t1").map(|b| f32::from(b.size.height));
    let whole = text(cx).unwrap();
    press(cx);
    frame(0, cx);
    frame(60, cx);
    let part = top(cx);
    let left = text(cx).unwrap_or_default();
    assert!(left > 0.0 && left < whole, "the text is not rolled up: {left} of {whole}");
    settle(cx);
    let closed = top(cx);
    assert!(opened > closed + 20.0, "the thought did not close: {opened} {closed}");
    assert!(part > closed && part < opened, "{part} is not between {closed} and {opened}");
}

/// A work group as the host reports it.
fn group(header: &str, running: bool) -> TranscriptRowRecord {
    let mut row = TranscriptRowRecord { key: "w".into(), r#type: "work".into(), ..Default::default() };
    let group = row.group.get_or_insert_with(Default::default);
    group.header = header.to_owned();
    group.running = running;
    row
}

#[gpui::test]
fn rows_of_a_window_behind_arrive_and_change_without_motion(cx: &mut TestAppContext) {
    let (transcript, _, cx) = open("another", cx);
    cx.deactivate_window();
    // A group that is not running has no sweep, so whatever asks for a frame is the row moving.
    for header in ["Read one.rs", "Read two.rs"] {
        transcript.update(cx, |t, cx| t.report_rows(SESSION, vec![group(header, false)], Vec::new(), cx));
        cx.run_until_parked();
        assert_eq!(frames(cx), 0, "{header} moves in a window nobody is looking at");
    }
}

/// The sweep is what says from across the screen that the agent is still at work.
#[gpui::test]
fn a_running_header_still_sweeps_in_a_window_behind(cx: &mut TestAppContext) {
    let (transcript, _, cx) = open("another", cx);
    cx.deactivate_window();
    transcript.update(cx, |t, cx| t.report_rows(SESSION, vec![group("Read one.rs", true)], Vec::new(), cx));
    cx.run_until_parked();
    assert!(frames(cx) > 0, "the running header stands still");
}
