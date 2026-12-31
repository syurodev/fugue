//! One long message, wide to narrow and back. Its words are boxes of one size in a wrapping row, so which word stands
//! where is exact.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use fugue_store::AppMove;
use gpui::prelude::*;
use gpui::{canvas, div, Bounds, Context, Entity, ListOffset, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, Window};
use gpui_component::message_scroller::{MessageScroller, MessageScrollerState};
use ui_kit::screen_px;

use crate::keep_place::KeepPlace;

pub(crate) const WORDS: usize = 1200;
pub(crate) const WORD: (f32, f32) = (50.0, 20.0);
pub(crate) const VIEW: f32 = 400.0;
pub(crate) const WIDE: f32 = 800.0;
pub(crate) const NARROW: f32 = 400.0;
const PAD: f32 = 12.0;

/// Where each word of the long message was last drawn.
type Drawn = Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>;
type Moves = Rc<RefCell<Vec<AppMove>>>;

/// What a test turns besides the width, and what it reads of the rows.
pub(crate) struct Knobs {
    pub(crate) height: Cell<f32>,
    /// The view does not start to follow by itself, as under a press.
    pub(crate) held: Cell<bool>,
    /// How many words the long message has.
    pub(crate) words: Cell<usize>,
    /// How often the long row was built.
    pub(crate) renders: Cell<usize>,
    /// Where each short row was last drawn.
    pub(crate) tops: RefCell<[Option<f32>; 8]>,
}

pub(crate) struct Harness {
    pub(crate) state: Entity<MessageScrollerState>,
    keep: KeepPlace,
    pub(crate) width: Rc<Cell<f32>>,
    drawn: Drawn,
    ended: Rc<Cell<usize>>,
    /// The number of the long message's row.
    long: Rc<Cell<usize>>,
    /// The view stands at a message that was just sent.
    room: Rc<Cell<bool>>,
    /// What the list's store was told.
    moves: Moves,
    knobs: Rc<Knobs>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (keep, state, drawn) = (self.keep.clone(), self.state.clone(), self.drawn.clone());
        let (ending, ended, long, moves) = (state.clone(), self.ended.clone(), self.long.clone(), self.moves.clone());
        // The room's hold (`Transcript::keep_view`): a view at a sent message does not start to follow by itself.
        if (self.room.get() || self.knobs.held.get()) && state.read(cx).is_following_tail() {
            let top = state.read(cx).logical_scroll_top();
            state.update(cx, |s, cx| s.scroll_to_offset(top, cx));
        }
        let before = keep.before(state.clone(), self.room.get(), move |step, cx| {
            moves.borrow_mut().push(step);
            if step == AppMove::End {
                ended.set(ended.get() + 1);
                ending.update(cx, |s, cx| s.scroll_to_end(cx));
            }
        });
        let after = keep.after(state.clone());
        let (pressed, pressed_list, list) = (keep.clone(), state.clone(), state.clone());
        let knobs = self.knobs.clone();
        let scroller = MessageScroller::new("kept", state, move |ix, _, _| {
            // Short rows, then the long message.
            let row = if ix != long.get() {
                let knobs = knobs.clone();
                let tell = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut gpui::App| {
                    knobs.tops.borrow_mut()[ix.min(7)] = Some(f32::from(bounds.top()));
                };
                div().h(screen_px(100.0)).child(canvas(tell, |_, _, _, _| {}).size_full()).into_any_element()
            } else {
                knobs.renders.set(knobs.renders.get() + 1);
                let words = (0..knobs.words.get()).map(|word| {
                    let drawn = drawn.clone();
                    let tell = move |bounds, _: &mut Window, _: &mut gpui::App| drawn.borrow_mut()[word] = Some(bounds);
                    div().w(screen_px(WORD.0)).h(screen_px(WORD.1)).child(canvas(tell, |_, _, _, _| {}).size_full())
                });
                div().flex().flex_wrap().w_full().children(words).into_any_element()
            };
            keep.row(ix, row, list.clone())
        })
        .with_list_style(gpui::StyleRefinement::default().pb(screen_px(PAD)).px(screen_px(0.0)))
        .with_row_style(gpui::StyleRefinement::default().pb(screen_px(0.0)))
        .scrollbar(false)
        .jump_button(false);
        div()
            .relative()
            .w(screen_px(self.width.get()))
            .h(screen_px(self.knobs.height.get()))
            .capture_any_mouse_down(move |event, _, cx| pressed.press(event.position.y, &pressed_list, cx))
            .child(before)
            .child(scroller)
            .child(after)
    }
}

pub(crate) struct Kept<'a> {
    pub(crate) view: Entity<Harness>,
    pub(crate) state: Entity<MessageScrollerState>,
    pub(crate) drawn: Drawn,
    pub(crate) ended: Rc<Cell<usize>>,
    pub(crate) long: Rc<Cell<usize>>,
    pub(crate) room: Rc<Cell<bool>>,
    pub(crate) moves: Moves,
    pub(crate) knobs: Rc<Knobs>,
    pub(crate) cx: &'a mut VisualTestContext,
}

/// What the first frame at a new width showed.
pub(crate) struct Frame {
    pub(crate) words: Vec<Option<Bounds<Pixels>>>,
    pub(crate) at_end: bool,
    pub(crate) top: ListOffset,
    /// How often the long row was built for this frame.
    pub(crate) renders: usize,
    pub(crate) tops: [Option<f32>; 8],
}

impl Frame {
    /// Where the word is, if it is in the view.
    pub(crate) fn y(&self, word: usize) -> Option<f32> {
        self.words[word].map(|b| f32::from(b.top())).filter(|y| *y > -WORD.1 && *y < VIEW)
    }
}

pub(crate) fn open(cx: &mut TestAppContext) -> Kept<'_> {
    cx.update(gpui_component::init);
    let state = cx.update(|cx| cx.new(|cx| MessageScrollerState::new(2, cx)));
    let drawn: Drawn = Rc::new(RefCell::new(vec![None; WORDS]));
    let (ended, long) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(1)));
    let row = long.clone();
    let room = Rc::new(Cell::new(false));
    let roomed = room.clone();
    let moves = Moves::default();
    let told_moves = moves.clone();
    let (held, told, count) = (state.clone(), drawn.clone(), ended.clone());
    let knobs = Rc::new(Knobs {
        height: Cell::new(VIEW),
        held: Cell::new(false),
        words: Cell::new(WORDS),
        renders: Cell::new(0),
        tops: RefCell::default(),
    });
    let turned = knobs.clone();
    let (view, cx) = cx.add_window_view(move |_, _| Harness {
        state: held,
        keep: KeepPlace::default(),
        width: Rc::new(Cell::new(WIDE)),
        drawn: told,
        ended: count,
        long: row,
        room: roomed,
        moves: told_moves,
        knobs: turned,
    });
    cx.simulate_resize(gpui::size(screen_px(WIDE), screen_px(VIEW)));
    let mut kept = Kept { view, state, drawn, ended, long, room, moves, knobs, cx };
    kept.draw();
    kept
}

impl Kept<'_> {
    /// One frame.
    pub(crate) fn draw(&mut self) {
        self.drawn.borrow_mut().iter_mut().for_each(|word| *word = None);
        self.cx.run_until_parked();
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
    }

    /// Takes the new width, says what its first frame showed, and lets the rest settle.
    pub(crate) fn width(&mut self, width: f32) -> Frame {
        self.width_with(width, 0)
    }

    /// As `width`, with `rows` added to the list in the same frame.
    pub(crate) fn width_with(&mut self, width: f32, rows: usize) -> Frame {
        let (view, state, drawn, knobs) = (self.view.clone(), self.state.clone(), self.drawn.clone(), self.knobs.clone());
        let frame = self.cx.update(|window, cx| {
            if rows > 0 {
                state.update(cx, |s, cx| assert!(s.append(rows, cx)));
            }
            view.read(cx).width.set(width);
            drawn.borrow_mut().iter_mut().for_each(|word| *word = None);
            knobs.renders.set(0);
            *knobs.tops.borrow_mut() = Default::default();
            window.refresh();
            window.draw(cx).clear(cx);
            let state = state.read(cx);
            let (renders, tops) = (knobs.renders.get(), *knobs.tops.borrow());
            Frame { words: drawn.borrow().clone(), at_end: !state.is_scrolled_up(), top: state.logical_scroll_top(), renders, tops }
        });
        self.draw();
        frame
    }

    pub(crate) fn scroll(&mut self, item_ix: usize, offset: f32) {
        let offset = ListOffset { item_ix, offset_in_item: screen_px(offset) };
        self.state.update(self.cx, |s, cx| assert!(s.scroll_to_offset(offset, cx)));
        self.draw();
    }

    /// Where the word is drawn, if it is in the view.
    pub(crate) fn word(&self, word: usize) -> Option<(f32, f32)> {
        let bounds = self.drawn.borrow()[word]?;
        let y = f32::from(bounds.top());
        (y > -WORD.1 && y < VIEW).then(|| (f32::from(bounds.left()), y))
    }

    /// The word whose line is at `y`, the first of that line.
    pub(crate) fn word_at(&self, y: f32) -> usize {
        (0..WORDS).find(|&w| self.word(w).is_some_and(|(_, top)| top <= y && y < top + WORD.1)).unwrap_or_else(|| panic!("no word at {y}"))
    }

    /// A running reply adds rows under the message, one at a time, each drawn.
    pub(crate) fn reply(&mut self, rows: usize) {
        for _ in 0..rows {
            let state = self.state.clone();
            state.update(self.cx, |s, cx| assert!(s.append(1, cx)));
            self.draw();
        }
    }

    pub(crate) fn at_end(&self) -> bool {
        self.state.read_with(self.cx, |s, _| !s.is_scrolled_up())
    }

    pub(crate) fn press(&mut self, y: f32) {
        let at = gpui::point(screen_px(10.0), screen_px(y));
        self.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        self.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.draw();
    }
}

#[gpui::test]
fn a_view_at_its_end_stays_there_at_every_width(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    assert!(kept.at_end() && kept.word(WORDS - 1).is_some());
    // What a press does first (FUG-644): the list stops following, at the same place.
    let top = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top());
    kept.state.update(kept.cx, |s, cx| assert!(s.scroll_to_offset(top, cx)));
    for width in [700.0, 550.0, NARROW, 600.0, WIDE] {
        kept.width(width);
        assert!(kept.at_end(), "left the end at {width}");
        assert!(kept.word(WORDS - 1).is_some(), "the last line is out of view at {width}");
    }
    assert_eq!(kept.ended.get(), 5);
}

#[gpui::test]
fn the_top_of_a_view_keeps_its_place_in_the_row(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    // Halfway down the message: word 320 opens the line at the top of the view.
    kept.scroll(1, 400.0);
    let first = kept.word_at(1.0);
    assert_eq!(first, 320);
    kept.width(NARROW);
    let now = kept.word_at(1.0);
    assert!(now.abs_diff(first) < 16, "the top went from word {first} to {now}");
    kept.width(WIDE);
    let back = kept.word_at(1.0);
    assert!(back.abs_diff(first) < 16, "and came back as {back}");
    assert_eq!(kept.ended.get(), 0);
}

#[gpui::test]
fn a_pressed_line_keeps_its_height_on_screen(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    // Just under the top of a line, so the point is the line's own start in every layout.
    let y = 321.0;
    let pressed = kept.word_at(y);
    kept.press(y);
    for width in [600.0, NARROW, WIDE] {
        kept.width(width);
        let (_, top) = kept.word(pressed).unwrap_or_else(|| panic!("word {pressed} is out of view at {width}"));
        assert!((top - y).abs() <= WORD.1, "word {pressed} is at {top} at {width}, pressed at {y}");
    }
}

#[gpui::test]
fn a_press_the_reader_scrolled_away_from_is_not_kept(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    kept.press(330.0);
    kept.scroll(1, 300.0);
    let first = kept.word_at(1.0);
    kept.width(NARROW);
    assert!(kept.word_at(1.0).abs_diff(first) < 16, "the old press moved the view");
}

#[gpui::test]
fn a_frame_at_the_same_width_moves_nothing(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    kept.press(330.0);
    let top = kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top().offset_in_item);
    kept.draw();
    kept.draw();
    assert_eq!(kept.state.read_with(kept.cx, |s, _| s.logical_scroll_top().offset_in_item), top);
}

#[gpui::test]
fn a_press_left_and_come_back_to_is_not_kept(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    kept.press(321.0);
    kept.scroll(1, 300.0);
    kept.scroll(1, 400.0);
    let first = kept.word_at(1.0);
    kept.width(NARROW);
    assert!(kept.word_at(1.0).abs_diff(first) < 16, "the old press moved the view");
}

#[gpui::test]
fn a_change_of_half_a_pixel_wraps_again_and_keeps_the_place(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    let first = kept.word_at(1.0);
    // One word fewer fits in a line.
    kept.width(WIDE - 0.5);
    assert!(kept.word_at(1.0).abs_diff(first) < 16, "the top went from word {first} to {}", kept.word_at(1.0));
}

#[gpui::test]
fn a_scroll_in_the_same_frame_as_a_new_width_is_the_place_kept(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    assert!(kept.at_end());
    let offset = ListOffset { item_ix: 1, offset_in_item: screen_px(400.0) };
    let (state, view) = (kept.state.clone(), kept.view.clone());
    kept.cx.update(|_, cx| {
        state.update(cx, |s, cx| assert!(s.scroll_to_offset(offset, cx)));
        view.update(cx, |view, cx| {
            view.width.set(NARROW);
            cx.notify();
        });
    });
    kept.draw();
    assert!(!kept.at_end(), "the scroll was undone");
    assert!(kept.word_at(1.0).abs_diff(320) < 16, "the top is word {}", kept.word_at(1.0));
}

#[gpui::test]
fn rows_put_in_above_in_the_same_frame_as_a_new_width_do_not_change_the_row_kept(cx: &mut TestAppContext) {
    let mut kept = open(cx);
    kept.scroll(1, 400.0);
    let (state, view, long) = (kept.state.clone(), kept.view.clone(), kept.long.clone());
    kept.cx.update(|_, cx| {
        long.set(3);
        state.update(cx, |s, cx| assert!(s.prepend(2, cx)));
        view.update(cx, |view, cx| {
            view.width.set(NARROW);
            cx.notify();
        });
    });
    kept.draw();
    assert!(kept.word_at(1.0).abs_diff(320) < 16, "the top is word {}", kept.word_at(1.0));
}
