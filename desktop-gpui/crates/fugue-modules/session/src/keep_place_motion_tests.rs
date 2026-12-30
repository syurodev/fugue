//! The first frame of every width of a slot's motion, for each keeper, and a press in a view at its end.

use fugue_store::AppMove;
use gpui::TestAppContext;

use crate::keep_place_tests::{open, Kept, NARROW, WIDE, WORD, WORDS};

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
    for width in [600.0, NARROW, WIDE] {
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
}
