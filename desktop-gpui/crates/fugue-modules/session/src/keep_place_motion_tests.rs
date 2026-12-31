//! The first frame of every width of a slot's motion, for each keeper, and a press in a view at its end.

use fugue_store::AppMove;
use gpui::prelude::*;
use gpui::TestAppContext;
use gpui_component::message_scroller::MessageScrollerState;
use ui_kit::screen_px;

use crate::keep_place_tests::{open, Kept, NARROW, VIEW, WIDE, WORD, WORDS};

/// The end of the message, a press at `y`, and the word that was pressed.
fn pressed_at_end(kept: &mut Kept<'_>, y: f32) -> usize {
    assert!(kept.at_end());
    let word = kept.word_at(y);
    kept.press(y);
    word
}

#[gpui::test]
fn a_view_at_its_end_stays_there_while_the_pressed_line_stays_in_view(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    pressed_at_end(&mut kept, 371.0);
    for width in [600.0, NARROW, VIEW, WIDE] {
        kept.width(width);
        assert!(kept.at_end() && kept.word(WORDS - 1).is_some(), "left the end at {width}");
    }
    // Still following: what the reply adds comes into view.
    kept.reply(3);
    assert!(kept.at_end(), "the follow was lost");
}

#[gpui::test]
fn a_line_pressed_high_in_a_view_at_its_end_is_not_taken_out_of_it(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    let y = 31.0;
    let pressed = pressed_at_end(&mut kept, y);
    for width in [NARROW, 500.0] {
        kept.width(width);
        let (_, top) = kept.word(pressed).unwrap_or_else(|| panic!("word {pressed} is out of view at {width}"));
        assert!((top - y).abs() <= WORD.1, "word {pressed} is at {top} at {width}, pressed at {y}");
        assert!(!kept.at_end(), "as any view above the end");
    }
    let top = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top().offset_in_item);
    kept.reply(3);
    assert!(!kept.at_end(), "the reply took the view along");
    assert_eq!(kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top().offset_in_item), top);
}

#[gpui::test]
fn a_pressed_line_a_followed_reply_has_carried_out_does_not_pull_the_view_back(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    pressed_at_end(&mut kept, 31.0);
    kept.reply(10);
    kept.width(NARROW);
    assert!(kept.at_end(), "an old press moved the view");
}

#[gpui::test]
fn a_press_before_a_jump_to_the_end_is_not_kept(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    // A hundred pixels above the end, so the pressed line is still in view after the jump.
    let end = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top().offset_in_item);
    kept.scroll(1, f32::from(end) / ui_kit::scale() - 100.0);
    kept.press(151.0);
    kept.state.update(kept.cx, |s, cx| s.scroll_to_end(cx));
    kept.draw();
    kept.width(NARROW);
    assert!(kept.at_end(), "an old press moved the view");
}
/// A slot's motion: every frame of it is a new width.
const MOTION: [f32; 12] = [740.0, 650.0, 560.0, 480.0, NARROW, 430.0, 500.0, 590.0, 680.0, 750.0, 790.0, WIDE];

/// The word stands at `y`, to a line, in the first frame of every width of a motion and after it.
fn holds_through_a_motion(kept: &mut Kept<'_>, word: usize, y: f32) {
    for width in MOTION {
        let first = kept.width(width).y(word).unwrap_or_else(|| panic!("word {word} is out of the first frame at {width}"));
        assert!((first - y).abs() <= WORD.1, "word {word} is at {first} in the first frame at {width}, not {y}");
        let settled = kept.word(word).map(|at| at.1);
        assert!(settled.is_some_and(|at| (at - y).abs() <= WORD.1), "word {word} is at {settled:?} after {width}");
    }
}

#[gpui::test]
fn the_first_frame_of_every_width_shows_the_end_of_a_view_that_stood_there(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    for width in MOTION {
        let first = kept.width(width);
        assert!(first.at_end && first.y(WORDS - 1).is_some(), "left the end in the first frame at {width}");
        assert!(kept.at_end() && kept.word(WORDS - 1).is_some(), "left the end after {width}");
    }
}

#[gpui::test]
fn the_first_frame_of_every_width_keeps_the_top_of_the_view(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    let word = kept.word_at(0.0);
    let y = kept.word(word).unwrap().1;
    holds_through_a_motion(&mut kept, word, y);
}

#[gpui::test]
fn the_first_frame_of_every_width_keeps_a_pressed_line(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    let word = kept.word_at(321.0);
    let y = kept.word(word).unwrap().1;
    kept.press(321.0);
    holds_through_a_motion(&mut kept, word, y);
}

#[gpui::test]
fn the_first_frame_of_every_width_keeps_a_line_pressed_high_in_a_view_at_its_end(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    let pressed = pressed_at_end(&mut kept, 31.0);
    for width in MOTION {
        let first = kept.width(width);
        let y = first.y(pressed).unwrap_or_else(|| panic!("the line is out of the first frame at {width}"));
        assert!(y >= -WORD.1 / 2.0 && y <= 31.0 + WORD.1, "the line is at {y} in the first frame at {width}");
        assert!(kept.word(pressed).is_some_and(|at| at.1 >= -WORD.1 / 2.0), "the line is out of view after {width}");
    }
}

#[gpui::test]
fn the_first_frame_of_every_width_keeps_the_end_under_a_line_it_still_shows(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    let pressed = pressed_at_end(&mut kept, 371.0);
    for width in [700.0, 600.0, 500.0, NARROW, 520.0, 700.0, WIDE] {
        let first = kept.width(width);
        assert!(first.at_end && first.y(WORDS - 1).is_some(), "left the end in the first frame at {width}");
        assert!(first.y(pressed).is_some(), "the line is out of the first frame at {width}");
        assert!(kept.at_end(), "left the end after {width}");
    }
}

#[gpui::test]
fn a_view_at_a_sent_message_is_left_to_its_room(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    // As the room leaves it: at the end of what there is, held there, with no follow.
    kept.room.set(true);
    let held = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top());
    kept.state.update(kept.cx, |s, cx| assert!(s.scroll_to_offset(held, cx)));
    kept.draw();
    kept.press(31.0);
    let held = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top());
    for width in MOTION {
        let first = kept.width(width);
        assert_eq!(first.top.item_ix, held.item_ix, "moved in the first frame at {width}");
        assert_eq!(first.top.offset_in_item, held.offset_in_item, "moved in the first frame at {width}");
    }
    assert_eq!(*kept.moves.borrow(), [], "the store is told nothing: nothing moved the view");
}

#[gpui::test]
fn a_line_a_reply_has_carried_out_is_not_pulled_back_when_a_wider_view_shows_it_again(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    pressed_at_end(&mut kept, 151.0);
    // Two rows of a reply carry the line out; at 1200 the message is short enough to show it again.
    kept.reply(2);
    kept.width(1200.0);
    kept.width(NARROW);
    assert!(kept.at_end(), "an old press moved the view");
}

#[gpui::test]
fn the_store_hears_of_every_move_of_the_view(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.width(700.0);
    assert_eq!(kept.moves.take(), [AppMove::End]);
    kept.scroll(1, 400.0);
    kept.width(600.0);
    assert_eq!(kept.moves.take(), [AppMove::From, AppMove::To]);
    // A line pressed high in a view at its end is moved off the end, from where it stood.
    kept.state.update(kept.cx, |s, cx| s.scroll_to_end(cx));
    kept.draw();
    kept.press(31.0);
    kept.width(450.0);
    assert_eq!(kept.moves.take(), [AppMove::From, AppMove::End, AppMove::To]);
}

/// A long row is laid out once a frame: a second layout costs as much as the first, on every frame of a motion.
fn builds_the_row_once(kept: &mut Kept<'_>, what: &str) {
    for width in MOTION {
        let frame = kept.width(width);
        assert_eq!(frame.renders, 1, "{what}: the long row was built {} times at {width}", frame.renders);
    }
}

#[gpui::test]
fn a_long_row_is_laid_out_once_a_frame_whatever_is_kept(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    builds_the_row_once(&mut kept, "the end");
    kept.scroll(1, 400.0);
    builds_the_row_once(&mut kept, "the top");
    kept.press(321.0);
    builds_the_row_once(&mut kept, "a pressed line");
    kept.state.update(kept.cx, |s, cx| s.scroll_to_end(cx));
    kept.draw();
    kept.press(31.0);
    builds_the_row_once(&mut kept, "a line pressed high at the end");
}

#[gpui::test]
fn a_line_pressed_low_stays_when_the_rows_from_its_row_down_become_less_than_a_view(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    // The long message, then three short rows.
    kept.long.set(0);
    kept.state.update(kept.cx, |s, cx| assert!(s.append(2, cx)));
    kept.draw();
    kept.scroll(0, 1220.0);
    let at = kept.width(WIDE + 1.0).tops[1].unwrap();
    kept.press(at + 20.0);
    let frame = kept.width(1600.0);
    let top = frame.tops[1].unwrap_or_else(|| panic!("the pressed row is out of the first frame"));
    assert!((top - at).abs() <= 1.0, "the pressed row is at {top}, not {at}");
    assert!(kept.knobs.tops.borrow()[1].is_some_and(|top| (top - at).abs() <= 1.0), "after it settled");
}

#[gpui::test]
fn a_pressed_line_is_kept_when_an_older_page_comes_in_front(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    let word = kept.word_at(321.0);
    let y = kept.word(word).unwrap().1;
    kept.press(321.0);
    kept.long.set(2);
    kept.state.update(kept.cx, |s, cx| assert!(s.prepend(1, cx)));
    kept.draw();
    let first = kept.width(NARROW).y(word).unwrap_or_else(|| panic!("the pressed line is out of view"));
    assert!((first - y).abs() <= WORD.1, "the pressed line is at {first}, not {y}");
}

#[gpui::test]
fn a_row_added_in_the_frame_of_a_new_width_does_not_make_a_following_view_a_moved_one(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    let pressed = pressed_at_end(&mut kept, 31.0);
    let first = kept.width_with(NARROW, 1);
    assert!(first.y(pressed).is_some(), "the pressed line is out of view");
}

#[gpui::test]
fn another_list_is_not_put_back_where_the_last_one_was(cx: &mut TestAppContext) {
    // At its end, so that the last list's end would be given to this one.
    let mut kept = open(cx);
    let other = kept.cx.update(|_, cx| cx.new(|cx| MessageScrollerState::new(2, cx)));
    kept.view.update(kept.cx, |view, _| view.state = other);
    kept.width(NARROW);
    assert_eq!(*kept.moves.borrow(), [], "another session took the last one's place");
}

#[gpui::test]
fn a_held_view_is_not_moved_by_a_new_height_and_a_later_reply(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    // As a selection leaves it (FUG-644): at the end, and held so that it does not start to follow.
    kept.knobs.held.set(true);
    kept.draw();
    let top = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top());
    // The composer grows a line, or a card comes in under the list.
    kept.knobs.height.set(VIEW - 30.0);
    kept.draw();
    kept.reply(2);
    let end = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top());
    assert_eq!((end.item_ix, end.offset_in_item), (top.item_ix, top.offset_in_item), "the view was carried off");
    assert_eq!(*kept.moves.borrow(), [], "the hold was let go");
}

#[gpui::test]
fn a_pressed_row_that_grown_rows_push_out_is_brought_back(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    // Three short rows, then a message that grows as the view narrows. The first is partly above the view.
    kept.knobs.words.set(100);
    kept.long.set(3);
    kept.state.update(kept.cx, |s, cx| assert!(s.append(2, cx)));
    kept.draw();
    assert!(kept.at_end());
    kept.press(30.0);
    kept.width(200.0);
    let top = kept.knobs.tops.borrow()[0].unwrap_or_else(|| panic!("the pressed row is out of view"));
    assert!(top > -100.0 && top < VIEW, "the pressed row is at {top}");
    assert_eq!(kept.moves.borrow().last(), Some(&AppMove::To), "the store did not hear where the view came to be");
}

#[gpui::test]
fn a_row_added_under_a_following_view_leaves_the_press_on_its_row(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    let pressed = pressed_at_end(&mut kept, 201.0);
    kept.reply(1);
    let y = kept.word(pressed).map(|at| at.1).unwrap_or_else(|| panic!("the reply took the line out of view"));
    let first = kept.width(NARROW).y(pressed).unwrap_or_else(|| panic!("the pressed line is out of view"));
    assert!((first - y).abs() <= WORD.1, "the pressed line is at {first}, not {y}");
}

#[gpui::test]
fn a_jump_to_the_end_in_the_frame_of_a_new_width_is_not_undone(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    let (state, view) = (kept.state.clone(), kept.view.clone());
    let at_end = kept.cx.update(|window, cx| {
        state.update(cx, |s, cx| s.scroll_to_end(cx));
        view.read(cx).width.set(NARROW);
        window.refresh();
        window.draw(cx).clear(cx);
        !state.read(cx).is_scrolled_up()
    });
    assert!(at_end, "the view went back to where it was before the jump");
}

/// Small steps, wide to narrow and back, as a slot that opens and closes.
fn there_and_back() -> impl Iterator<Item = f32> {
    (1..=10).chain((0..10).rev()).map(|step| WIDE - 30.0 * step as f32)
}

/// A motion, from a view inside the long row `ix`: each first frame shows what stays, and the view ends where it was.
fn comes_back(kept: &mut Kept<'_>, ix: usize, press: Option<f32>) {
    let what = format!("row {ix}, pressed at {press:?}");
    let start = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top());
    if let Some(y) = press {
        kept.press(y);
    }
    let word = kept.word_at(press.unwrap_or(1.0));
    for round in 0..3 {
        for width in there_and_back() {
            let first = kept.width(width);
            assert_eq!(first.y(word), kept.word(word).map(|at| at.1), "{what}: the first frame at {width} is not the settled one");
        }
        let end = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top());
        let by = f32::from(end.offset_in_item - start.offset_in_item);
        assert!(end.item_ix == start.item_ix && by.abs() <= 1.0, "{what}: {by} off after round {round}");
    }
}

#[gpui::test]
fn a_motion_brings_a_view_in_the_first_row_back(cx: &mut TestAppContext) {
    for press in [None, Some(201.0)] {
        let mut kept = open(cx);
        kept.long.set(0);
        kept.state.update(kept.cx, |s, cx| assert!(s.append(1, cx)));
        kept.draw();
        kept.scroll(0, 400.0);
        comes_back(&mut kept, 0, press);
    }
}

#[gpui::test]
fn a_motion_brings_a_view_in_the_last_row_back(cx: &mut TestAppContext) {
    for press in [None, Some(201.0)] {
        let mut kept = open(cx);
        kept.scroll(1, 400.0);
        comes_back(&mut kept, 1, press);
    }
}

#[gpui::test]
fn a_scroll_in_the_first_row_in_the_frame_of_a_new_width_is_kept_to_the_pixel(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.long.set(0);
    kept.state.update(kept.cx, |s, cx| assert!(s.append(1, cx)));
    kept.draw();
    kept.scroll(0, 400.0);
    let (state, view) = (kept.state.clone(), kept.view.clone());
    let top = kept.cx.update(|window, cx| {
        let at = gpui::ListOffset { item_ix: 0, offset_in_item: screen_px(500.0) };
        state.update(cx, |s, cx| assert!(s.scroll_to_offset(at, cx)));
        // A width that wraps the words as before, so the same offset is the same line.
        view.read(cx).width.set(WIDE + 1.0);
        window.refresh();
        window.draw(cx).clear(cx);
        state.read(cx).logical_scroll_top()
    });
    kept.draw();
    let end = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top().offset_in_item);
    assert!((f32::from(end) / ui_kit::scale() - 500.0).abs() <= 1.0, "moved to {end:?} ({top:?} in the frame)");
}

#[gpui::test]
fn a_pressed_line_is_still_kept_after_a_width_at_which_the_end_shows_it(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    // A little above the end: 1200 words, 16 to a row, then the list's padding, less the view and 100.
    kept.scroll(1, (WORDS / 16) as f32 * WORD.1 + 12.0 - VIEW - 100.0);
    let pressed = kept.word_at(151.0);
    kept.press(151.0);
    // Wider, the view reaches its end; wider again, the end shows the line with nothing to move.
    kept.width(1200.0);
    kept.width(1600.0);
    let first = kept.width(NARROW);
    assert!(first.y(pressed).is_some(), "the pressed line is out of view");
}
