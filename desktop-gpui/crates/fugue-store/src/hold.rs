//! Holding the reader's place at the end of a transcript (FUG-644). A list that follows its tail sets its position to
//! the end on every layout, so what a press opens would push the pressed line up. `Hold` keeps the place the view had
//! at the press; whatever changes a height puts the view back there first, which stops the follow.
//!
//! One pin at the press is not enough: a view still at its end starts to follow again on the next layout, and what the
//! press asked for (a detail, the rest of a message) or the reply being written grows only later. So the place is kept
//! at every change and every draw until the view leaves it, which only the reader or a jump does. The pin made while
//! drawing asks for no further frame: GPUI drops a notify of an entity it is drawing.

use gpui::{px, Context, Entity, ListOffset};
use gpui_component::message_scroller::MessageScrollerState;

use crate::row_motion::{Top, View};
use crate::transcript::Transcript;

/// The app itself moves a view, for a new width: what remembers a place learns it, so it is not taken for the reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMove {
    /// The view is about to leave the place it is at.
    From,
    /// It is laid out at its new place.
    To,
    /// It goes back to its end.
    End,
}

#[derive(Default)]
pub struct Hold {
    at: Option<Top>,
    /// The view the app is moving was held where it was.
    carried: bool,
}

impl Hold {
    /// Holds the view where it is. Only a view that follows its tail needs it: any other keeps its place by itself.
    /// Right after a jump to the end the list has no row at its top until it is laid out, so there is no place yet.
    fn press(&mut self, view: View, rows: usize) {
        if view.following_tail && view.top.item_ix < rows {
            self.at = Some(view.top);
        }
    }

    pub fn release(&mut self) {
        self.at = None;
    }

    pub fn is_held(&self) -> bool {
        self.at.is_some()
    }

    /// Holds the view at `top`, whether or not it follows its tail.
    pub(crate) fn keep(&mut self, top: Top) {
        self.at = Some(top);
    }

    /// Whether the view still stands where it is held.
    fn stands(&self, top: Top) -> bool {
        self.at.is_some_and(|at| near(at, top))
    }
}

/// Whether two places are the same to the eye.
pub fn near(a: Top, b: Top) -> bool {
    a.item_ix == b.item_ix && (a.offset - b.offset).abs() < 1.0
}

/// Where the scroller's view is.
pub(crate) fn view_of(scroller: &MessageScrollerState) -> View {
    let top = scroller.logical_scroll_top();
    View { top: Top { item_ix: top.item_ix, offset: f32::from(top.offset_in_item) }, following_tail: scroller.is_following_tail() }
}

pub(crate) fn scroll_to<T: 'static>(top: Top, scroller: &Entity<MessageScrollerState>, cx: &mut Context<T>) {
    let offset = ListOffset { item_ix: top.item_ix, offset_in_item: px(top.offset) };
    scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(offset, cx));
}

impl Hold {
    pub(crate) fn press_on<T: 'static>(&mut self, scroller: &Entity<MessageScrollerState>, cx: &Context<T>) {
        let state = scroller.read(cx);
        self.press(view_of(state), state.item_count());
    }

    /// The hold goes with a view the app moves.
    pub(crate) fn app_moves<T: 'static>(&mut self, step: AppMove, scroller: &Entity<MessageScrollerState>, cx: &Context<T>) {
        let top = view_of(scroller.read(cx)).top;
        match step {
            AppMove::From => self.carried = self.stands(top),
            AppMove::To if std::mem::take(&mut self.carried) => self.keep(top),
            AppMove::To | AppMove::End => {}
        }
    }

    /// Call before a change of the rows or their heights. True when the place is held: call `moved` after it.
    pub(crate) fn pin<T: 'static>(&mut self, scroller: &Entity<MessageScrollerState>, cx: &mut Context<T>) -> bool {
        let view = view_of(scroller.read(cx));
        if !self.stands(view.top) {
            self.release();
            return false;
        }
        if view.following_tail {
            scroll_to(view.top, scroller, cx);
        }
        true
    }

    /// The rows changed under a held view: the same line may have another index now.
    pub(crate) fn moved<T: 'static>(&mut self, scroller: &Entity<MessageScrollerState>, cx: &Context<T>) -> Top {
        let top = view_of(scroller.read(cx)).top;
        self.at = Some(top);
        top
    }

    /// A press opened or closed something in the row at `ix`, which is measured again. What was closed holds nothing
    /// afterwards: the reader is done with it, so a view back at its end follows again.
    pub(crate) fn toggled<T: 'static>(&mut self, ix: usize, opened: bool, scroller: &Entity<MessageScrollerState>, cx: &mut Context<T>) {
        self.press_on(scroller, cx);
        self.pin(scroller, cx);
        scroller.update(cx, |scroller, cx| scroller.remeasure_items(ix..ix + 1, cx));
        if !opened {
            self.release();
        }
    }
}

impl Transcript {
    /// The reader selects text, presses a link or asks for more of a row: the view stays where it is from now on, and
    /// what is open stays open.
    pub fn hold_view(&mut self, cx: &mut Context<Self>) {
        if let Some(live) = self.live.as_mut() {
            live.rows.keep_open();
        }
        self.hold.press_on(&self.scroller, cx);
    }

    /// The view is about to be drawn. Text is laid out off the main thread, so a row can grow with no change here: the
    /// place is kept on every draw. A view that left it lets it go. Says whether the view stands at a message that was
    /// just sent (`room.rs`).
    pub fn keep_view(&mut self, cx: &mut Context<Self>) -> bool {
        let at_message = self.keep_at_message(cx);
        self.hold.pin(&self.scroller, cx);
        at_message
    }

    /// A view the reader had not scrolled stays unscrolled where the app puts it, so a message they send from there is
    /// still where the view goes. At its end it stays there, whatever a press held before.
    pub fn app_moves(&mut self, step: AppMove, cx: &mut Context<Self>) {
        let view = view_of(self.scroller.read(cx));
        match step {
            AppMove::From => self.unscrolled = !self.anchor.scrolled_up(view),
            AppMove::To if std::mem::take(&mut self.unscrolled) => self.anchor.parked(view.top),
            AppMove::To => {}
            AppMove::End => {
                self.hold.release();
                self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
            }
        }
        self.hold.app_moves(step, &self.scroller, cx);
    }

    /// A press changed the height of the row at `ix`.
    pub(crate) fn toggled(&mut self, ix: usize, opened: bool, cx: &mut Context<Self>) {
        let following = self.scroller.read(cx).is_following_tail();
        self.forget_heights([ix], cx);
        self.hold.toggled(ix, opened, &self.scroller, cx);
        if following {
            // The app stopped the follow, not the reader: a message they send now is still where the view goes.
            self.anchor.parked(view_of(self.scroller.read(cx)).top);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(item_ix: usize, offset: f32, following_tail: bool) -> View {
        View { top: Top { item_ix, offset }, following_tail }
    }

    #[test]
    fn a_view_that_follows_is_held_until_it_leaves_the_place() {
        let mut hold = Hold::default();
        hold.press(at(3, 20.0, true), 8);
        assert!(hold.stands(Top { item_ix: 3, offset: 20.4 }));
        assert!(!hold.stands(Top { item_ix: 3, offset: 60.0 }));
        assert!(!hold.stands(Top { item_ix: 4, offset: 20.0 }));
        hold.release();
        assert!(!hold.is_held());
    }

    #[test]
    fn a_view_the_reader_moved_and_one_with_no_row_at_its_top_are_not_held() {
        let mut hold = Hold::default();
        hold.press(at(3, 20.0, false), 8);
        assert!(!hold.stands(Top { item_ix: 3, offset: 20.0 }));
        hold.press(at(8, 0.0, true), 8);
        assert!(!hold.stands(Top { item_ix: 8, offset: 0.0 }));
    }

    #[test]
    fn a_second_press_after_the_follow_stopped_keeps_the_place() {
        let mut hold = Hold::default();
        hold.press(at(3, 20.0, true), 8);
        hold.press(at(3, 20.0, false), 8);
        assert!(hold.stands(Top { item_ix: 3, offset: 20.0 }));
    }

    #[gpui::test]
    fn a_hold_goes_with_a_view_the_app_moves(cx: &mut gpui::TestAppContext) {
        let transcript = gpui::AppContext::new(cx, |cx| Transcript::demo_host_rows("s", cx));
        transcript.update(cx, |t, cx| {
            let place = |offset| Top { item_ix: 2, offset };
            scroll_to(place(5.0), &t.scroller, cx);
            t.hold.keep(place(5.0));
            t.app_moves(AppMove::From, cx);
            scroll_to(place(40.0), &t.scroller, cx);
            t.app_moves(AppMove::To, cx);
            assert!(t.hold.stands(place(40.0)));
            // A view that had left its hold carries none.
            scroll_to(place(90.0), &t.scroller, cx);
            t.app_moves(AppMove::From, cx);
            scroll_to(place(120.0), &t.scroller, cx);
            t.app_moves(AppMove::To, cx);
            assert!(!t.hold.stands(place(120.0)));
        });
    }

    #[gpui::test]
    fn a_view_taken_back_to_its_end_is_held_no_more(cx: &mut gpui::TestAppContext) {
        let transcript = gpui::AppContext::new(cx, |cx| Transcript::demo_host_rows("s", cx));
        transcript.update(cx, |t, cx| {
            t.hold.keep(Top { item_ix: 2, offset: 5.0 });
            t.app_moves(AppMove::End, cx);
            assert!(!t.hold.is_held());
            assert!(t.scroller.read(cx).is_following_tail());
        });
    }
}
