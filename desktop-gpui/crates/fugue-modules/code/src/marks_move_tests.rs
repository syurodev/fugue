//! What a hand or a second press does to a move on its way, and the old lines sideways (FUG-496).

use gpui::{ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext};

use super::*;

/// A press of Next that the view has had no frame after.
fn press(slot: &Entity<CodeSlot>, step: Step, cx: &mut VisualTestContext) -> u32 {
    cx.update(|window, cx| slot.update(cx, |slot, cx| slot.step_change(step, window, cx)));
    slot.read_with(cx, |slot, _| slot.marks.stepped.map_or(0, |stepped| stepped.line))
}

#[gpui::test]
fn a_press_during_a_glide_goes_on_from_where_it_is_bound(cx: &mut TestAppContext) {
    for path in ["a.rs", "a.md"] {
        let mut open = shown(path, cx);
        open.added("s1", "end", &[11, 101, 201, 301]);
        let (slot, cx) = (open.slot.clone(), &mut *open.cx);
        assert_eq!([step(&slot, Step::Next, cx), press(&slot, Step::Next, cx), press(&slot, Step::Next, cx)], [11, 101, 201], "{path}");
    }
}

#[gpui::test]
fn a_scroll_by_hand_ends_a_glide_and_what_it_remembered(cx: &mut TestAppContext) {
    // Back toward where the glide came from, and on past it.
    for by in [-40.0, 40.0] {
        let mut open = shown("a.rs", cx);
        open.added("s1", "end", &[11, 101, 201, 301]);
        let slot = open.slot.clone();
        assert_eq!([step(&slot, Step::Next, open.cx), step(&slot, Step::Next, open.cx)], [11, 101]);
        assert_eq!(press(&slot, Step::Next, open.cx), 201);
        // One frame of the glide, then the wheel, then the frame that sees it: the next press comes while the
        // glide would still have run.
        let frame = |cx: &mut VisualTestContext| {
            cx.executor().advance_clock(std::time::Duration::from_millis(40));
            cx.update(|window, cx| window.simulate_next_frame(cx));
        };
        frame(open.cx);
        let position = gpui::point(ui_kit::screen_px(300.0), ui_kit::screen_px(500.0));
        let delta = ScrollDelta::Pixels(gpui::point(ui_kit::screen_px(0.0), ui_kit::screen_px(-by)));
        open.cx.simulate_event(ScrollEvent { position, delta, ..ScrollEvent::default() });
        frame(open.cx);
        assert_eq!(press(&slot, Step::Next, open.cx), 201, "{by}: from what is in view, not from the line bound for");
    }
}

#[gpui::test]
fn a_block_opened_above_does_not_count_as_a_scroll(cx: &mut TestAppContext) {
    let mut open = shown("a.rs", cx);
    let read = open.read("s1", "end");
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_changed(read, &[(1, "gone", false)], &[101, 201, 301]).unwrap());
    open.answer(update);
    let slot = open.slot.clone();
    assert_eq!([step(&slot, Step::Next, open.cx), step(&slot, Step::Next, open.cx)], [1, 101]);
    slot.update(open.cx, |slot, cx| slot.toggle_old(1, cx));
    frames(open.cx);
    assert_eq!(step(&slot, Step::Next, open.cx), 201);
}

/// The left edge of the old line `name`.
fn left(name: &'static str, cx: &mut VisualTestContext) -> gpui::Pixels {
    let Some(row) = cx.debug_bounds(name) else { panic!("no {name}") };
    row.left()
}

fn sideways(at: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext) {
    let delta = ScrollDelta::Pixels(gpui::point(ui_kit::screen_px(-200.0), ui_kit::screen_px(0.0)));
    cx.simulate_event(ScrollEvent { position: at, delta, ..ScrollEvent::default() });
    frames(cx);
}

const LONG: &str = "a very long line that goes on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on END";

/// The answer of one removed line at the top, opened.
fn opened(open: &mut Open<'_>, last: &str, gone: &str) {
    let read = open.read("s1", last);
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_changed(read, &[(1, gone, false)], &[]).unwrap());
    open.answer(update);
    open.press_red_line();
}

#[gpui::test]
fn old_lines_move_sideways_with_the_code(cx: &mut TestAppContext) {
    let mut open = shown("a.rs", cx);
    opened(&mut open, LONG, "gone");
    let before = left("old-row:gone", open.cx);
    sideways(gpui::point(ui_kit::screen_px(300.0), ui_kit::screen_px(500.0)), open.cx);
    let after = left("old-row:gone", open.cx);
    assert!(before - after > ui_kit::screen_px(100.0), "{before:?} {after:?}");
}

#[gpui::test]
fn a_long_old_line_is_reached_by_scrolling_its_block(cx: &mut TestAppContext) {
    const NAME: &str = "old-row:a very long line that goes on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on END";
    for path in ["a.rs", "a.md"] {
        let mut open = shown(path, cx);
        opened(&mut open, "end", LONG);
        let before = left(NAME, open.cx);
        let Some(block) = open.cx.debug_bounds("old-block") else { panic!("no block") };
        sideways(block.center(), open.cx);
        let after = left(NAME, open.cx);
        assert!(before - after > ui_kit::screen_px(100.0), "{path}: {before:?} {after:?}");
    }
}

#[gpui::test]
fn one_press_in_the_reading_view_opens_every_change_of_a_place(cx: &mut TestAppContext) {
    let mut open = shown("a.md", cx);
    let read = open.read("s1", "end");
    // Both between the first paragraph and the second.
    let gone = [(2, "first gone", false), (3, "second gone", true)];
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_changed(read, &gone, &[]).unwrap());
    open.answer(update);
    // They stand under the whole first piece, which is far taller than the view.
    let Some(line) = open.cx.debug_bounds("deleted-line") else { panic!("no red line") };
    open.wheel(f32::from(line.top() - ui_kit::screen_px(500.0)));
    open.press_red_line();
    for name in ["old-row:first gone", "old-row:second gone", "old-row:… cut here: only a part of the old text was sent"] {
        assert!(open.cx.debug_bounds(name).is_some(), "{name}");
    }
}
