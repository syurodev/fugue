//! The way back to the end of a transcript: the view slides there, a reader who scrolls on the way keeps their place,
//! and with reduced motion it is there at once.

use std::time::Duration;

use fugue_module_session::TranscriptView;
use fugue_store::{SessionStore, Transcript};
use gpui::prelude::*;
use gpui::{Entity, ListOffset, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::sample_data;

const SESSION: &str = sample_data::ACTIVE_SESSION_ID;

/// A frame of a display of 60 a second.
fn frame(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

fn write(transcript: &Entity<Transcript>, item: &str, lines: usize, cx: &mut VisualTestContext) {
    let text = "A line of a long reply.\n\n".repeat(lines);
    transcript.update(cx, |t, cx| t.demo_write(item, text, cx));
    cx.run_until_parked();
}

/// Two long replies, read from the top.
fn open(reduced: bool, cx: &mut TestAppContext) -> (Entity<Transcript>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        fugue_module_session::install_composer(cx);
        cx.set_reduce_motion(reduced);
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
    cx.run_until_parked();
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(600.0)));
    cx.run_until_parked();
    let transcript = shown.unwrap();
    write(&transcript, "a1", 60, cx);
    write(&transcript, "a2", 60, cx);
    scroll_to_row(&transcript, 0, cx);
    for _ in 0..30 {
        frame(cx);
    }
    assert!(!following(&transcript, cx));
    (transcript, cx)
}

fn scroll_to_row(transcript: &Entity<Transcript>, ix: usize, cx: &mut VisualTestContext) {
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| assert!(s.scroll_to_item(ix, cx)));
    cx.run_until_parked();
}

fn following(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> bool {
    transcript.read_with(cx, |t, cx| t.scroller().read(cx).is_following_tail())
}

/// The row at the top and how far into it: it only grows on the way down.
fn place(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> (usize, f32) {
    let ListOffset { item_ix, offset_in_item } = transcript.read_with(cx, |t, cx| t.scroller().read(cx).logical_scroll_top());
    (item_ix, f32::from(offset_in_item))
}

fn jump(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) {
    transcript.update(cx, |t, cx| t.jump_to_end(cx));
    cx.run_until_parked();
}

/// The places of the frames until the view follows its end again, at most `frames` of them.
fn places_to_the_end(transcript: &Entity<Transcript>, frames: usize, cx: &mut VisualTestContext) -> Vec<(usize, f32)> {
    let mut places = Vec::new();
    for _ in 0..frames {
        frame(cx);
        if following(transcript, cx) {
            return places;
        }
        places.push(place(transcript, cx));
    }
    panic!("the view is not at its end after {frames} frames: {places:?}");
}

#[gpui::test]
fn the_way_back_to_the_end_is_slid(cx: &mut TestAppContext) {
    let (transcript, cx) = open(false, cx);
    let start = place(&transcript, cx);
    jump(&transcript, cx);
    let mut places = places_to_the_end(&transcript, 90, cx);
    places.insert(0, start);
    assert!(places.windows(2).all(|two| two[1] >= two[0]), "it went back on the way: {places:?}");
    places.dedup();
    assert!(places.len() >= 8, "it jumped: {places:?}");
}

#[gpui::test]
fn a_reader_who_scrolls_on_the_way_keeps_their_place(cx: &mut TestAppContext) {
    let (transcript, cx) = open(false, cx);
    jump(&transcript, cx);
    for _ in 0..5 {
        frame(cx);
    }
    scroll_to_row(&transcript, 1, cx);
    for _ in 0..90 {
        frame(cx);
    }
    assert_eq!(place(&transcript, cx), (1, 0.0));
    assert!(!following(&transcript, cx));
}

#[gpui::test]
fn a_reader_who_scrolls_as_the_end_is_reached_keeps_their_place(cx: &mut TestAppContext) {
    let (transcript, cx) = open(false, cx);
    jump(&transcript, cx);
    // The view is at its end; the step that finds it there is the next one.
    places_to_the_end(&transcript, 90, cx);
    scroll_to_row(&transcript, 0, cx);
    for _ in 0..30 {
        frame(cx);
    }
    assert_eq!(place(&transcript, cx), (0, 0.0));
    assert!(!following(&transcript, cx));
}

#[gpui::test]
fn what_is_written_on_the_way_is_reached_too(cx: &mut TestAppContext) {
    let (transcript, cx) = open(false, cx);
    jump(&transcript, cx);
    for _ in 0..5 {
        frame(cx);
    }
    write(&transcript, "a2", 90, cx);
    places_to_the_end(&transcript, 120, cx);
}

/// Some hundred screens to go: the way is cut short, and the last of it is still slid.
fn a_far_end_is_soon_reached(item: &str, cx: &mut TestAppContext) {
    let (transcript, cx) = open(false, cx);
    write(&transcript, item, 1_500, cx);
    scroll_to_row(&transcript, 0, cx);
    for _ in 0..30 {
        frame(cx);
    }
    jump(&transcript, cx);
    let mut places = places_to_the_end(&transcript, 75, cx);
    places.dedup();
    assert!(places.len() >= 8, "it jumped: {places:?}");
}

#[gpui::test]
fn past_a_very_long_reply_the_end_is_soon_reached(cx: &mut TestAppContext) {
    a_far_end_is_soon_reached("a1", cx);
}

#[gpui::test]
fn to_the_bottom_of_a_very_long_last_reply_is_soon_reached(cx: &mut TestAppContext) {
    a_far_end_is_soon_reached("a2", cx);
}

#[gpui::test]
fn with_reduced_motion_the_end_is_there_at_once(cx: &mut TestAppContext) {
    let (transcript, cx) = open(true, cx);
    jump(&transcript, cx);
    frame(cx);
    assert!(following(&transcript, cx));
}

#[gpui::test]
fn the_jump_button_slides_too(cx: &mut TestAppContext) {
    let (transcript, cx) = open(false, cx);
    let button = cx.debug_bounds("jump-to-latest").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    let mut places = places_to_the_end(&transcript, 90, cx);
    places.dedup();
    assert!(places.len() >= 8, "it jumped: {places:?}");
}
