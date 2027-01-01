//! The reader's place at the end of a transcript (FUG-644): what a press opens, a selection or a link holds the view,
//! and the end takes it back.

use std::time::Duration;

use fugue_module_session::TranscriptView;
use fugue_store::{SessionStore, Transcript};
use gpui::prelude::*;
use gpui::{Entity, ListOffset, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::sample_data;

const SESSION: &str = sample_data::ACTIVE_SESSION_ID;
/// The finished thought of the demo: closed until it is pressed, and tall once open.
const THOUGHT: (&str, usize) = ("thought:t1", 1);
const LAST_REPLY: &str = "a2";

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// The demo's host rows in a view of `height`, at the end.
fn open(cx: &mut TestAppContext, height: f32) -> (Entity<Transcript>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        fugue_module_session::install_composer(cx);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let approvals = store.read(cx).approvals().clone();
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(height)));
    draw(cx);
    let transcript = shown.unwrap();
    to_end(&transcript, cx);
    assert!(following(&transcript, cx));
    (transcript, cx)
}

fn to_end(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) {
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    draw(cx);
}

fn following(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> bool {
    transcript.read_with(cx, |t, cx| t.scroller().read(cx).is_following_tail())
}

fn top(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> (usize, gpui::Pixels) {
    let ListOffset { item_ix, offset_in_item } = transcript.read_with(cx, |t, cx| t.scroller().read(cx).logical_scroll_top());
    (item_ix, offset_in_item)
}

/// The last reply is written further: `lines` lines of it are there now.
fn write(transcript: &Entity<Transcript>, lines: usize, cx: &mut VisualTestContext) {
    let text = "A line of the reply.\n\n".repeat(lines);
    transcript.update(cx, |t, cx| t.demo_write(LAST_REPLY, text, cx));
    draw(cx);
}

fn press_thought(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) {
    transcript.update(cx, |t, cx| t.toggle_open(THOUGHT.0, false, THOUGHT.1, cx));
    draw(cx);
}

#[gpui::test]
fn a_row_opened_at_the_end_keeps_its_line_while_a_reply_is_written(cx: &mut TestAppContext) {
    // Tall enough that the thought is in view, short enough that the list scrolls.
    let (transcript, cx) = open(cx, 740.0);
    let place = top(&transcript, cx);
    assert!(place.0 <= THOUGHT.1 && place != (0, screen_px(0.0)), "the thought is not in a view at the end: {place:?}");
    press_thought(&transcript, cx);
    // What was opened grows over a moment: until it has, there is nothing yet to be away from the end by.
    settle(cx);
    assert_eq!(top(&transcript, cx), place, "opening moved the pressed line");
    assert!(!following(&transcript, cx));
    write(&transcript, 8, cx);
    assert_eq!(top(&transcript, cx), place, "the reply moved the pressed line");
    to_end(&transcript, cx);
    write(&transcript, 16, cx);
    assert!(following(&transcript, cx), "the end did not take the follow back");
    assert_ne!(top(&transcript, cx), place);
}

/// One frame of a slide, `millis` after the one before.
fn frame(millis: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

/// The height the opened thought is drawn at.
fn thought_height(cx: &mut VisualTestContext) -> f32 {
    cx.debug_bounds("unfold-under:thought:t1").map_or(0.0, |bounds| f32::from(bounds.size.height))
}

/// Frames for longer than anything slides.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..40 {
        frame(20, cx);
    }
}

#[gpui::test]
fn closing_what_was_opened_leaves_the_line_and_follows_again(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 740.0);
    let place = top(&transcript, cx);
    press_thought(&transcript, cx);
    press_thought(&transcript, cx);
    // What was closed is rolled up over a moment, and the view is at its end once it has.
    settle(cx);
    assert_eq!(top(&transcript, cx), place);
    assert!(following(&transcript, cx), "the view is at its end with nothing open");
    write(&transcript, 8, cx);
    settle(cx);
    assert!(following(&transcript, cx));
    assert_ne!(top(&transcript, cx), place);
}

#[gpui::test]
fn the_pressed_line_stands_while_what_it_opens_and_closes_slides(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 740.0);
    // Old enough that its rows slide, as they are in a window that has been up a while.
    settle(cx);
    let place = top(&transcript, cx);
    for pass in ["opening", "closing"] {
        press_thought(&transcript, cx);
        let mut heights = Vec::new();
        for step in 0..30 {
            frame(20, cx);
            heights.push(thought_height(cx));
            // Under a pixel is the same place, as the hold counts it: the view takes its end up again while the last
            // of a pixel is still to slide.
            let (item, offset) = top(&transcript, cx);
            let still = item == place.0 && (offset - place.1).abs() < screen_px(1.0);
            assert!(still, "{pass} moved the pressed line at step {step}: {item} {offset:?} from {place:?}");
        }
        // Without this the check above would pass as well with the thought taken at once.
        let tall = heights.iter().copied().fold(0.0, f32::max);
        assert!(heights.iter().any(|h| *h > 1.0 && *h < tall - 1.0), "{pass} did not slide: {heights:?}");
    }
    assert!(following(&transcript, cx), "the end did not take the follow back");
    write(&transcript, 8, cx);
    settle(cx);
    assert!(following(&transcript, cx));
    assert_ne!(top(&transcript, cx), place);
}

#[gpui::test]
fn a_reply_written_while_a_row_is_still_opening_leaves_the_pressed_line(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 740.0);
    settle(cx);
    let place = top(&transcript, cx);
    press_thought(&transcript, cx);
    for (step, lines) in [(0, 2), (1, 5), (2, 8)] {
        write(&transcript, lines, cx);
        frame(20, cx);
        assert_eq!(top(&transcript, cx), place, "the reply moved the pressed line at step {step}");
    }
    settle(cx);
    assert_eq!(top(&transcript, cx), place);
    assert!(!following(&transcript, cx));
}

#[gpui::test]
fn a_held_view_stays_when_text_arrives_later_and_scrolling_gives_the_follow_back(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 420.0);
    let place = top(&transcript, cx);
    // A link, a selection or "Show more": nothing changes its height yet, and the list still says it is at its end.
    transcript.update(cx, |t, cx| t.hold_view(cx));
    draw(cx);
    draw(cx);
    write(&transcript, 8, cx);
    assert_eq!(top(&transcript, cx), place);
    assert!(!following(&transcript, cx));
    // Held again, then the reader scrolls away and comes back to the end with nothing new in between.
    to_end(&transcript, cx);
    transcript.update(cx, |t, cx| t.hold_view(cx));
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| assert!(s.scroll_to_item(1, cx)));
    draw(cx);
    to_end(&transcript, cx);
    write(&transcript, 16, cx);
    assert!(following(&transcript, cx), "a hold the reader left came back");
}

#[gpui::test]
fn selecting_text_holds_the_view(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 420.0);
    write(&transcript, 12, cx);
    assert!(following(&transcript, cx));
    let place = top(&transcript, cx);
    let (from, to) = (gpui::point(screen_px(120.0), screen_px(150.0)), gpui::point(screen_px(260.0), screen_px(240.0)));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(gpui::point(screen_px(180.0), screen_px(200.0)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    draw(cx);
    write(&transcript, 24, cx);
    assert_eq!(top(&transcript, cx), place, "the text moved under the selection");
    assert!(!following(&transcript, cx));
}

#[gpui::test]
fn a_press_that_selects_nothing_does_not_hold(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 420.0);
    write(&transcript, 12, cx);
    cx.simulate_click(gpui::point(screen_px(180.0), screen_px(200.0)), Modifiers::none());
    draw(cx);
    write(&transcript, 24, cx);
    assert!(following(&transcript, cx));
}

/// The window at `width`, as when a slot opens beside the transcript or is dragged.
fn narrow(width: f32, cx: &mut VisualTestContext) {
    cx.simulate_resize(gpui::size(screen_px(width), screen_px(420.0)));
    draw(cx);
}

fn at_end(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> bool {
    transcript.read_with(cx, |t, cx| !t.scroller().read(cx).is_scrolled_up())
}

/// The list itself keeps following when its width changes: only a press, which stops the follow, could lose the end.
#[gpui::test]
fn a_following_view_still_follows_at_another_width(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 420.0);
    narrow(450.0, cx);
    assert!(following(&transcript, cx));
}

#[gpui::test]
fn a_press_that_narrows_a_transcript_at_its_end_leaves_it_there(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 420.0);
    let long = "A sentence of a long answer that wraps again in a narrow view. ".repeat(60);
    transcript.update(cx, |t, cx| t.demo_write(LAST_REPLY, long, cx));
    draw(cx);
    // A link, as a file reference is: the view is held where it is.
    transcript.update(cx, |t, cx| t.hold_view(cx));
    draw(cx);
    for width in [450.0, 700.0, 900.0] {
        narrow(width, cx);
        assert!(at_end(&transcript, cx), "left the end at {width}");
    }
}

#[gpui::test]
fn a_narrower_transcript_scrolled_up_keeps_its_place_in_a_long_message(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 420.0);
    let long = "A sentence of a long answer that wraps again in a narrow view. ".repeat(240);
    transcript.update(cx, |t, cx| t.demo_write(LAST_REPLY, long, cx));
    draw(cx);
    narrow(900.0, cx);
    // Some way up from the end, inside the long message.
    to_end(&transcript, cx);
    let (row, end) = top(&transcript, cx);
    assert!(end > screen_px(400.0), "the message is not taller than the view: {row} {end:?}");
    let middle = ListOffset { item_ix: row, offset_in_item: end - screen_px(200.0) };
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| assert!(s.scroll_to_offset(middle, cx)));
    draw(cx);
    assert!(!at_end(&transcript, cx));
    narrow(450.0, cx);
    let (ix, offset) = top(&transcript, cx);
    // About twice as far down a row about twice as tall.
    let (least, most) = (middle.offset_in_item * 1.3, middle.offset_in_item * 2.3);
    assert!(ix == row && offset > least && offset < most, "not the same place: {ix} {offset:?} of {:?}", middle.offset_in_item);
    assert!(!at_end(&transcript, cx), "the view went to the end");
}

#[gpui::test]
fn a_line_pressed_with_the_mouse_is_not_taken_out_of_a_narrower_transcript(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx, 700.0);
    transcript.update(cx, |t, cx| t.demo_write(LAST_REPLY, "word ".repeat(2000), cx));
    draw(cx);
    to_end(&transcript, cx);
    cx.simulate_click(gpui::point(screen_px(200.0), screen_px(60.0)), Modifiers::none());
    draw(cx);
    narrow(450.0, cx);
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    assert!(scroller.read_with(cx, |s, _| s.is_scrolled_up()), "the press did not reach the keeper of the place");
}
