//! "Jump to latest" floats over the rows: a press on it goes to the end and does nothing to the row under it.

use fugue_module_session::TranscriptView;
use fugue_store::{SessionStore, Transcript};
use gpui::prelude::*;
use gpui::{point, Entity, ListOffset, Modifiers, Pixels, Point, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::sample_data;

/// The finished thought of the demo, closed until it is pressed, and its row.
const THOUGHT: &str = "t1";
const THOUGHT_ROW: usize = 1;

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn open(cx: &mut TestAppContext) -> (Entity<Transcript>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        // The button is there at once instead of fading in.
        cx.set_reduce_motion(true);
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
    (shown.unwrap(), cx)
}

/// The view at the start of the list in a window of `height`, with the thought closed.
fn place(transcript: &Entity<Transcript>, height: usize, cx: &mut VisualTestContext) {
    if thought_is_open(transcript, cx) {
        let key = fugue_store::RowsState::thought_toggle_key(THOUGHT);
        transcript.update(cx, |t, cx| t.toggle_open(&key, false, THOUGHT_ROW, cx));
    }
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(height as f32)));
    draw(cx);
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| s.scroll_to_offset(ListOffset { item_ix: 0, offset_in_item: screen_px(0.0) }, cx));
    draw(cx);
}

fn thought_is_open(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> bool {
    transcript.read_with(cx, |t, _| t.rows().is_some_and(|rows| rows.thought_is_open(THOUGHT)))
}

fn following(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> bool {
    transcript.read_with(cx, |t, cx| t.scroller().read(cx).is_following_tail())
}

fn press(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_click(at, Modifiers::none());
    draw(cx);
}

#[gpui::test]
fn a_press_on_the_button_does_not_reach_the_row_under_it(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx);
    let at = |height: usize, up: usize, left: f32| point(screen_px(450.0 - left), screen_px((height - up) as f32));
    // How far the button is above the bottom of the window.
    let up = (6..300)
        .step_by(6)
        .find(|up| {
            place(&transcript, 420, cx);
            press(at(420, *up, 0.0), cx);
            following(&transcript, cx)
        })
        .unwrap();
    // The rows stay where they are while the window grows, so the button passes over each of them.
    let mut over_the_thought = 0;
    for height in (up + 30..420).step_by(6) {
        place(&transcript, height, cx);
        press(at(height, up, 60.0), cx);
        if !thought_is_open(&transcript, cx) {
            continue;
        }
        over_the_thought += 1;
        place(&transcript, height, cx);
        press(at(height, up, 0.0), cx);
        assert!(following(&transcript, cx), "the button took no press at {height}");
        assert!(!thought_is_open(&transcript, cx), "the row under the button was pressed too at {height}");
    }
    assert!(over_the_thought > 0, "the button never was over the thought");
}

#[gpui::test]
fn the_button_has_a_dot_only_while_a_turn_runs_below_the_view(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx);
    let dot = |cx: &mut VisualTestContext| cx.debug_bounds("running-below").is_some();
    place(&transcript, 300, cx);
    assert!(transcript.read_with(cx, |t, _| t.turn_runs()));
    assert!(dot(cx), "a turn runs below the view");
    transcript.update(cx, |t, cx| t.set_live_turn(None, cx));
    draw(cx);
    assert!(!dot(cx), "the turn is over");
    transcript.update(cx, |t, cx| t.set_live_turn(Some(Default::default()), cx));
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    draw(cx);
    assert!(!dot(cx), "the reader is at the end");
}
