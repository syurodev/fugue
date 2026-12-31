//! What of a red line can be pressed (FUG-496): large enough to be found, and nothing meant for text.

use gpui::{point, Bounds, MouseButton, Pixels, Point, TestAppContext};

use super::*;

/// Presses at `at` and says whether that opened the removed lines, which it then shuts again.
fn opens(open: &mut Open<'_>, at: Point<Pixels>) -> bool {
    open.cx.simulate_click(at, Modifiers::default());
    frames(open.cx);
    let opened = open.cx.debug_bounds("old-block").is_some();
    if opened {
        open.press_red_line();
        assert!(open.cx.debug_bounds("old-block").is_none());
    }
    opened
}

fn area(open: &mut Open<'_>) -> Bounds<Pixels> {
    let Some(area) = open.cx.debug_bounds("deleted-line") else { panic!("no red line") };
    area
}

/// One removed line above line `line` of `text`.
fn removed_above(open: &mut Open<'_>, text: &str, line: u32) {
    let mut read = open.read("s1", "end");
    read.body = FileBody::Text { total_lines: text.lines().count() as u64, content: text.into(), truncated: false };
    read.size = text.len() as u64;
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_changed(read, &[(line, "gone", false)], &[]).unwrap());
    open.answer(update);
}

/// Drags over the row at `y` from `from` to `to` and copies what that selected.
fn selected(open: &mut Open<'_>, y: Pixels, from: Pixels, to: Pixels) -> String {
    open.cx.simulate_mouse_down(point(from, y), MouseButton::Left, Modifiers::default());
    open.cx.simulate_mouse_move(point(to, y), MouseButton::Left, Modifiers::default());
    open.cx.simulate_mouse_up(point(to, y), MouseButton::Left, Modifiers::default());
    frames(open.cx);
    open.cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" });
    open.cx.update(|_, cx| ui_kit::clipboard_text(cx)).unwrap_or_default()
}

/// Every edge of the area opens, and one pixel past each does not.
fn edges(open: &mut Open<'_>, what: &str) {
    let area = area(open);
    let one = ui_kit::screen_px(1.0);
    let (left, right, top, bottom) = (area.left(), area.right() - one, area.top(), area.bottom() - one);
    for at in [point(left, top), point(right, top), point(left, bottom), point(right, bottom)] {
        assert!(opens(open, at), "{what}: {at:?} of {area:?}");
    }
    let mid = area.center();
    for at in [point(area.right() + one, mid.y), point(mid.x, area.bottom() + one)] {
        assert!(!opens(open, at), "{what}: {at:?} past {area:?}");
    }
    if area.top() > one {
        assert!(!opens(open, point(mid.x, area.top() - one)), "{what}: above {area:?}");
    }
}

#[gpui::test]
fn the_reading_view_takes_a_press_well_beyond_the_red_line(cx: &mut TestAppContext) {
    const TEXT: &str = "# One\n\nfirst words\n\n# Two\n\nsecond words\n";
    // At the top of the document, between two pieces and at its end.
    for line in [1, 5, 8] {
        let mut open = shown("a.md", cx);
        removed_above(&mut open, TEXT, line);
        let held = area(&mut open);
        let size = (held.size.width, held.size.height);
        assert!(size.0 >= ui_kit::screen_px(28.0) && size.1 >= ui_kit::screen_px(14.0), "{size:?}");
        // The slot's own left edge: the test view starts there.
        assert_eq!(held.left(), ui_kit::screen_px(0.0));
        edges(&mut open, &format!("line {line}"));
        // The removed lines stand where they did, clear of the slot's edge.
        open.press_red_line();
        assert_eq!(open.cx.debug_bounds("old-block").map(|block| block.left()), Some(ui_kit::screen_px(4.0)));
    }
}

#[gpui::test]
fn text_next_to_a_red_line_is_still_selected(cx: &mut TestAppContext) {
    let mut open = shown("a.md", cx);
    removed_above(&mut open, "# One\n\nfirst words\n\n# Two\n\nsecond words\n", 5);
    let held = area(&mut open);
    // The first row of the piece under the boundary, from where its text starts.
    let copied = selected(&mut open, held.bottom() + ui_kit::screen_px(9.0), ui_kit::screen_px(21.0), ui_kit::screen_px(200.0));
    assert!(copied.contains("Two"), "{copied:?}");
    assert!(open.cx.debug_bounds("old-block").is_none());
}

#[gpui::test]
fn the_code_view_takes_a_press_in_the_whole_number_column(cx: &mut TestAppContext) {
    let mut open = shown("a.rs", cx);
    let read = open.read("s1", "end");
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_changed(read, &[(5, "gone", false)], &[]).unwrap());
    open.answer(update);
    let held = area(&mut open);
    // The whole number column, inside the editor's own margin.
    assert_eq!(held.size.height, ui_kit::screen_px(12.0));
    assert!(held.left() < ui_kit::screen_px(20.0) && held.size.width > ui_kit::screen_px(20.0), "{held:?}");
    edges(&mut open, "code");
    // The text of the row above the boundary, a little past the column.
    let copied =
        selected(&mut open, held.center().y - ui_kit::screen_px(8.0), held.right() + ui_kit::screen_px(30.0), ui_kit::screen_px(500.0));
    assert!(!copied.is_empty() && "line 4".ends_with(&copied), "{copied:?}");
    assert!(open.cx.debug_bounds("old-block").is_none());
}

#[gpui::test]
fn the_old_lines_and_their_bar_stand_in_line_with_the_page(cx: &mut TestAppContext) {
    let mut open = shown("a.md", cx);
    let text = "# One\n\nfirst words\n\n# Two\n\nsecond words\n";
    let mut read = open.read("s1", "end");
    read.body = FileBody::Text { total_lines: 7, content: text.into(), truncated: false };
    read.size = text.len() as u64;
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_changed(read, &[(5, "gone", false)], &[1]).unwrap());
    open.answer(update);
    open.press_red_line();
    let mut left = |name: &'static str| {
        let Some(at) = open.cx.debug_bounds(name) else { panic!("no {name}") };
        at.left()
    };
    assert_eq!(left("old-bar"), left("piece-bar"));
    assert_eq!(left("old-text:gone"), left("page-text"));
}

#[gpui::test]
fn a_red_line_after_the_end_of_a_long_document_can_be_pressed_whole(cx: &mut TestAppContext) {
    let mut open = shown("a.md", cx);
    let read = open.read("s1", "end");
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_changed(read, &[(401, "gone", false)], &[]).unwrap());
    open.answer(update);
    open.wheel(1_000_000.0);
    let held = area(&mut open);
    assert!(opens(&mut open, point(held.center().x, held.bottom() - ui_kit::screen_px(1.0))), "{held:?}");
}
