//! What a hand or a second press does to a move on its way, and the old lines sideways (FUG-496).

use fugue_store::{FileBody, FileRead};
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

thread_local!(static WAITING: std::cell::RefCell<Vec<(std::sync::Arc<str>, fugue_docview::Answer<fugue_docview::Read>)>> = Default::default());

/// Answers when the test does.
fn later(content: std::sync::Arc<str>) -> fugue_docview::Answered<fugue_docview::Read> {
    let (sender, answered) = fugue_docview::answer();
    WAITING.with_borrow_mut(|waiting| waiting.push((content, sender)));
    answered
}

#[gpui::test]
fn a_press_while_a_document_is_parsed_goes_on_from_where_it_is_bound(cx: &mut TestAppContext) {
    let changes = [10, 385, 392, 399];
    let mut open = shown("a.md", cx);
    open.added("s1", "end", &changes);
    let slot = open.slot.clone();
    assert_eq!([step(&slot, Step::Next, open.cx), step(&slot, Step::Next, open.cx)], [10, 385]);
    slot.update(open.cx, |slot, _| slot.read_pieces = later);
    open.added("s2", "another end", &changes);
    // No frames here: the parse is not to run out of its time.
    assert_eq!(press(&slot, Step::Next, open.cx), 392, "pressed with the pieces still to come");
    for (content, sender) in WAITING.take() {
        let reading = fugue_docview::read_pieces(content);
        let cut = loop {
            match reading.taken() {
                Some(cut) => break cut.unwrap_or(Err(fugue_docview::Refusal::Slow)),
                None => std::thread::yield_now(),
            }
        };
        sender.send(cut);
    }
    frames(open.cx);
    assert_eq!(step(&slot, Step::Next, open.cx), 399);
}

#[gpui::test]
fn a_step_in_a_document_lands_on_its_line_with_a_block_open_under_the_piece(cx: &mut TestAppContext) {
    // One piece of two hundred lines, and forty removed lines after it.
    let mut open = shown("a.md", cx);
    let content: String =
        ["```\n".to_owned()].into_iter().chain((0..200).map(|n| format!("row {n}\n"))).chain(["```\n".to_owned()]).collect();
    let body = FileBody::Text { total_lines: 202, content: content.as_str().into(), truncated: false };
    let read = FileRead { size: content.len() as u64, body, ..open.read("s1", "") };
    let gone: String = (0..40).map(|n| format!("gone {n}\n")).collect();
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_changed(read, &[(203, &gone, false)], &[60]).unwrap());
    open.answer(update);
    let slot = open.slot.clone();
    // Back from the top, which goes round to the added line.
    let landed = |open: &mut Open<'_>| {
        assert_eq!(step(&slot, Step::Previous, open.cx), 60);
        let Some(text) = open.cx.debug_bounds("page-text") else { panic!("no text") };
        text.top()
    };
    let shut = landed(&mut open);
    slot.update(open.cx, |slot, cx| slot.toggle_old(203, cx));
    frames(open.cx);
    open.wheel(-100_000.0);
    assert_eq!(landed(&mut open), shut);
}
