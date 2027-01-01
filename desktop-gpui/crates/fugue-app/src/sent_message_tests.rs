//! A message that was just sent stays near the top while its reply grows under it (FUG-656): the scripted turn (FUG-643)
//! in a real layout.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fugue_module_session::TranscriptView;
use fugue_store::{DemoReader, SessionStore, Transcript};
use gpui::prelude::*;
use gpui::{div, Context, Entity, ListOffset, TestAppContext, VisualTestContext, Window};
use gpui_component::message_scroller::MessageScrollerState;
use gpui_component::Root;
use ui_kit::screen_px;

const TICK: Duration = Duration::from_millis(20);
/// Longer than the script, so a step that never comes fails instead of hanging.
const MAX_TICKS: usize = 2_000;
/// Where the message lands: 64 dp of the item before it stay in sight. The list starts at the top of the window here.
const PLACE: Option<f32> = Some(64.0);

fn open(cx: &mut TestAppContext) -> (Entity<Transcript>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(true);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        fugue_module_session::install_composer(cx);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let transcript = cx.new(|cx| Transcript::demo_turn("sent-message", DemoReader::Sent, cx));
        let approvals = store.read(cx).approvals().clone();
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    resize(900.0, 700.0, cx);
    (shown.unwrap(), cx)
}

fn resize(width: f32, height: f32, cx: &mut VisualTestContext) {
    cx.simulate_resize(gpui::size(screen_px(width), screen_px(height)));
    cx.run_until_parked();
}

/// Plays on until `step` and says where the message was at every tick, from the first one it was drawn at.
fn play_to(step: &str, transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> Vec<Option<f32>> {
    let mut places = Vec::new();
    for _ in 0..MAX_TICKS {
        if transcript.read_with(cx, |t, _| t.demo_step()) == Some(step) {
            return places.into_iter().skip_while(Option::is_none).collect();
        }
        cx.executor().advance_clock(TICK);
        cx.run_until_parked();
        places.push(message(cx));
    }
    panic!("the script never came to {step}");
}

/// How far the message is under the top of the view.
fn message(cx: &mut VisualTestContext) -> Option<f32> {
    cx.debug_bounds("transcript-row:sent").map(|bounds| f32::from(bounds.top()).round())
}

fn button(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("running-below").is_some()
}

fn top(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> ListOffset {
    transcript.read_with(cx, |t, cx| t.scroller().read(cx).logical_scroll_top())
}

#[gpui::test]
fn the_message_stays_where_it_landed_for_the_whole_turn(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx);
    let places = play_to("older page", &transcript, cx);
    assert!(places.len() > 500, "{}", places.len());
    let moved: Vec<_> = places.iter().enumerate().filter(|(_, place)| **place != PLACE).collect();
    assert!(moved.is_empty(), "{moved:?}");
}

#[gpui::test]
fn the_button_shows_once_the_reply_is_longer_than_the_view_and_follows_it(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx);
    play_to("one line arrives", &transcript, cx);
    assert!(!button(cx), "all of the reply is in view");
    play_to("fast detail opened", &transcript, cx);
    play_to("reply streams", &transcript, cx);
    assert!(button(cx), "the reply goes on below the view");
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    play_to("turn ends", &transcript, cx);
    assert!(scroller.read_with(cx, |s, _| s.is_following_tail()));
}

#[gpui::test]
fn the_message_keeps_its_place_when_the_window_changes(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx);
    play_to("one line arrives", &transcript, cx);
    for (width, height) in [(900.0, 500.0), (900.0, 800.0), (420.0, 800.0), (900.0, 700.0)] {
        resize(width, height, cx);
        assert_eq!(message(cx), PLACE, "{width} by {height}");
    }
    let places = play_to("turn ends", &transcript, cx);
    assert!(places.iter().all(|place| *place == PLACE), "{places:?}");
}

#[gpui::test]
fn a_reader_who_scrolls_up_after_sending_is_not_moved(cx: &mut TestAppContext) {
    // Just above the message, with the empty room still in view, and far above it.
    for (rows_up, into) in [(1, 10.0), (6, 5.0)] {
        let (transcript, cx) = open(cx);
        play_to("one line arrives", &transcript, cx);
        let sent = transcript.read_with(cx, |t, _| t.rows().unwrap().rows().iter().position(|row| row.key == "sent").unwrap());
        let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
        let place = ListOffset { item_ix: sent - rows_up, offset_in_item: screen_px(into) };
        scroller.update(cx, |s, cx| assert!(s.scroll_to_offset(place, cx)));
        cx.run_until_parked();
        for step in ["ten lines arrive", "fast detail opened", "slow detail opened"] {
            play_to(step, &transcript, cx);
            let now = top(&transcript, cx);
            assert_eq!((now.item_ix, now.offset_in_item), (place.item_ix, place.offset_in_item), "{rows_up} up, {step}");
        }
    }
}

/// As `open`, with motion on.
fn open_moving(cx: &mut TestAppContext) -> (Entity<Transcript>, &mut VisualTestContext) {
    let (transcript, cx) = open(cx);
    cx.update(|window, cx| {
        cx.set_reduce_motion(false);
        // The test platform opens a window behind, where nothing moves.
        window.activate_window();
    });
    cx.run_until_parked();
    (transcript, cx)
}

/// A frame of a display.
fn frame(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(TICK);
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

/// Draws frames until `step`, and says where the message was in every one that showed it.
fn frames_to(step: &str, transcript: &Entity<Transcript>, cx: &mut VisualTestContext) -> Vec<f32> {
    let mut places = Vec::new();
    for _ in 0..MAX_TICKS {
        if transcript.read_with(cx, |t, _| t.demo_step()) == Some(step) {
            return places;
        }
        frame(cx);
        places.extend(message(cx));
    }
    panic!("the script never came to {step}");
}

#[gpui::test]
fn a_sent_message_is_slid_up_to_its_place(cx: &mut TestAppContext) {
    let (transcript, cx) = open_moving(cx);
    let mut places = frames_to("thought starts", &transcript, cx);
    let place = PLACE.unwrap();
    assert_eq!(places.last(), Some(&place), "{places:?}");
    assert!(places.windows(2).all(|two| two[1] <= two[0]), "it went back on the way: {places:?}");
    assert!(places.iter().all(|at| *at >= place), "it went past its place: {places:?}");
    places.dedup();
    assert!(places.len() >= 6, "it jumped: {places:?}");
}

#[gpui::test]
fn a_reader_who_scrolls_while_the_message_slides_keeps_their_place(cx: &mut TestAppContext) {
    let (transcript, cx) = open_moving(cx);
    frames_to("message sent", &transcript, cx);
    for _ in 0..4 {
        frame(cx);
    }
    let sent = transcript.read_with(cx, |t, _| t.rows().unwrap().rows().iter().position(|row| row.key == "sent").unwrap());
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    let place = ListOffset { item_ix: sent - 6, offset_in_item: screen_px(5.0) };
    scroller.update(cx, |s, cx| assert!(s.scroll_to_offset(place, cx)));
    cx.run_until_parked();
    frames_to("ten lines arrive", &transcript, cx);
    let now = top(&transcript, cx);
    assert_eq!((now.item_ix, now.offset_in_item), (place.item_ix, place.offset_in_item));
}

/// The next frame's view as it is first drawn, before anything it asked for has run.
fn first_drawn(scroller: &Entity<MessageScrollerState>, cx: &mut VisualTestContext) -> (usize, f32) {
    cx.executor().advance_clock(TICK);
    let drawn = cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        scroller.read(cx).logical_scroll_top()
    });
    cx.run_until_parked();
    (drawn.item_ix, f32::from(drawn.offset_in_item))
}

#[gpui::test]
fn no_frame_of_the_slide_goes_back_or_past_the_message(cx: &mut TestAppContext) {
    let (transcript, cx) = open_moving(cx);
    frames_to("message sent", &transcript, cx);
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    let places: Vec<_> = (0..40).map(|_| first_drawn(&scroller, cx)).collect();
    let (row, into) = *places.last().unwrap();
    let back = |two: &[(usize, f32)]| two[1].0 < two[0].0 || (two[1].0 == two[0].0 && two[1].1 <= two[0].1 - 1.0);
    assert!(!places.windows(2).any(back), "it went back on the way: {places:?}");
    assert!(places.iter().all(|at| *at <= (row, into + 1.0)), "it went past {row}+{into}: {places:?}");
    assert_eq!(message(cx), PLACE, "{places:?}");
}

/// Every frame is read as it is first drawn, before anything it asked for has run: a view put right one frame later has
/// still been seen out of place.
#[gpui::test]
fn no_frame_of_the_turn_moves_the_view_from_the_sent_message(cx: &mut TestAppContext) {
    let (transcript, cx) = open_moving(cx);
    frames_to("thought starts", &transcript, cx);
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    let stood = top(&transcript, cx);
    let mut moved = Vec::new();
    for _ in 0..MAX_TICKS {
        if transcript.read_with(cx, |t, _| t.demo_step()) == Some("turn ends") {
            break;
        }
        let (row, into) = first_drawn(&scroller, cx);
        if row != stood.item_ix || (into - f32::from(stood.offset_in_item)).abs() >= 1.0 {
            moved.push((row, into));
        }
    }
    assert!(moved.is_empty(), "from {}+{:?}: {moved:?}", stood.item_ix, stood.offset_in_item);
}

/// The view in a column of a width the test sets, as a slot's motion does it.
struct Column {
    view: Entity<TranscriptView>,
    width: Rc<Cell<f32>>,
}

impl Render for Column {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(screen_px(self.width.get())).h_full().child(self.view.clone())
    }
}

#[gpui::test]
fn no_frame_of_a_slot_motion_takes_the_sent_message_from_its_place(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(true);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        fugue_module_session::install_composer(cx);
    });
    let width = Rc::new(Cell::new(900.0));
    let mut shown = None;
    let column = width.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let transcript = cx.new(|cx| Transcript::demo_turn("sent-message", DemoReader::Sent, cx));
        let approvals = store.read(cx).approvals().clone();
        shown = Some(transcript.clone());
        let view = cx.new(|cx| TranscriptView::new(transcript, approvals, cx));
        Root::new(cx.new(|_| Column { view, width: column }), window, cx)
    });
    resize(900.0, 700.0, cx);
    let transcript = shown.unwrap();
    play_to("one line arrives", &transcript, cx);
    assert_eq!(message(cx), PLACE);
    let scroller = transcript.read_with(cx, |t, _| t.scroller().clone());
    for next in [820.0, 700.0, 560.0, 460.0, 600.0, 760.0, 900.0] {
        // A new width may wrap the row above the message, and the room then puts the message back (`keep_message_place`).
        let was = top(&transcript, cx);
        width.set(next);
        // The first frame at the new width, read before anything it asked for has run.
        let first = cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scroller = scroller.read(cx);
            (scroller.logical_scroll_top(), scroller.is_following_tail())
        });
        assert!(!first.1, "the first frame at {next} follows the end");
        assert_eq!((first.0.item_ix, first.0.offset_in_item), (was.item_ix, was.offset_in_item), "the first frame at {next}");
        cx.run_until_parked();
        assert_eq!(message(cx), PLACE, "after {next}");
    }
}

#[gpui::test]
fn a_message_sent_while_the_window_is_behind_is_in_its_place_at_once(cx: &mut TestAppContext) {
    let (transcript, cx) = open_moving(cx);
    cx.deactivate_window();
    let mut places = frames_to("thought starts", &transcript, cx);
    places.dedup();
    assert_eq!(places, [PLACE.unwrap()]);
}

#[gpui::test]
fn a_window_left_during_the_slide_has_the_message_in_its_place_at_once(cx: &mut TestAppContext) {
    let (transcript, cx) = open_moving(cx);
    frames_to("message sent", &transcript, cx);
    for _ in 0..4 {
        frame(cx);
    }
    assert_ne!(message(cx), PLACE, "the slide was over before the window was left");
    cx.deactivate_window();
    frame(cx);
    assert_eq!(message(cx), PLACE);
}
