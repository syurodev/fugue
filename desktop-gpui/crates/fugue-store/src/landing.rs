//! The view goes to a user message and keeps some of the item before it in sight (FUG-645). How tall that item is, is
//! known only once the list is laid out, so the row itself asks for the room above it the first time it is drawn there
//! (`trow.rs`); until then this holds which row that is.

use crate::hold::AppMove;
use gpui::Context;

use crate::hold::{scroll_to, view_of};
use crate::transcript::Transcript;

/// How a view is taken back to its end, or on to a message that was just sent.
#[derive(Default)]
pub(crate) struct Back {
    slides: bool,
    asked: bool,
    /// The row of the sent message the view is sliding to.
    to_message: Option<String>,
}

impl Transcript {
    /// The composer is about to send into the running turn (`true`) or to start one: the first is followed at the end of
    /// the list, the second lands near its top.
    pub fn expect_steered(&mut self, steered: bool) {
        self.anchor.expect_steered(steered);
    }

    /// A view that slides back to its end says so: it is then asked, not moved.
    pub fn can_slide(&mut self) {
        self.back.slides = true;
    }

    /// Whether the view is moved by sliding: it can, and motion is not reduced.
    pub(crate) fn slides(&self, cx: &Context<Self>) -> bool {
        self.back.slides && !cx.reduce_motion()
    }

    /// Takes a view back to its end.
    pub fn jump_to_end(&mut self, cx: &mut Context<Self>) {
        self.back.to_message = None;
        if self.back.slides {
            self.back.asked = true;
            cx.notify();
        } else {
            self.app_moves(AppMove::End, cx);
        }
    }

    /// Whether a slide was asked for since the view last looked.
    pub fn take_slide_asked(&mut self) -> bool {
        std::mem::take(&mut self.back.asked)
    }

    /// Sends the view on its way from where it stands to the message at `ix`. A view that follows its tail has to stop
    /// first: the room under the message would take it there in one step.
    pub(crate) fn slide_to(&mut self, ix: usize, key: String, cx: &mut Context<Self>) {
        let view = view_of(self.scroller.read(cx));
        // Nothing to slide over: the view is at the message or past it.
        if view.top.item_ix >= ix {
            return self.land_on(ix, cx);
        }
        scroll_to(view.top, &self.scroller, cx);
        self.hold.release();
        self.anchor.parked(view.top);
        self.landing = None;
        self.back.to_message = Some(key);
        self.back.asked = true;
        cx.notify();
    }

    /// Whether the view is on its way to the row `key`.
    pub(crate) fn is_slid_to(&self, key: &str) -> bool {
        self.back.to_message.as_deref() == Some(key)
    }

    /// The row the view is sliding to, when it is a sent message.
    pub fn sliding_to(&self) -> Option<usize> {
        let key = self.back.to_message.as_deref()?;
        self.rows()?.rows().iter().rposition(|row| row.key == key)
    }

    /// A step of that way was taken: it is the app that moved the view.
    pub fn slid(&mut self, cx: &Context<Self>) {
        self.anchor.parked(view_of(self.scroller.read(cx)).top);
    }

    /// The slide is over. `arrived` puts the view exactly at its message; otherwise the reader took it elsewhere.
    pub fn slide_over(&mut self, arrived: bool, cx: &mut Context<Self>) {
        let ix = self.sliding_to();
        self.back.to_message = None;
        match ix {
            Some(ix) if arrived => self.land_on(ix, cx),
            _ => self.room.iter().for_each(|room| room.let_go()),
        }
    }

    /// Puts the row at `ix` near the top of the view, and says that it is the app that moved the view.
    pub fn land_on(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(key) = self.rows().and_then(|state| state.rows().get(ix)).map(|row| row.key.clone()) else { return };
        self.scroller.update(cx, |scroller, cx| scroller.scroll_to_item(ix, cx));
        self.anchor.parked(view_of(self.scroller.read(cx)).top);
        self.landing = Some(key);
        cx.notify();
    }

    /// Whether the row `key` still has to ask for the room above it.
    pub fn is_landing(&self, key: &str) -> bool {
        self.landing.as_deref() == Some(key)
    }

    /// The row asked for the room above it and the list has moved: the view is parked where it stands now.
    pub fn landed(&mut self, cx: &Context<Self>) {
        if let Some(key) = self.landing.take() {
            let top = view_of(self.scroller.read(cx)).top;
            self.anchor.parked(top);
            self.rest_at_message(&key, top);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{px, AppContext as _, ListOffset, TestAppContext};

    use super::*;
    use crate::hold::AppMove;
    use crate::row_motion::{Target, Top};

    #[gpui::test]
    fn a_message_sent_after_a_landing_is_still_anchored(cx: &mut TestAppContext) {
        let transcript = cx.new(|cx| Transcript::demo_host_rows("s", cx));
        transcript.update(cx, |t, cx| {
            t.land_on(3, cx);
            // The list made the room above the row: the view stands in the row before it.
            scroll_to(Top { item_ix: 2, offset: 40.0 }, &t.scroller, cx);
            t.landed(cx);
            assert!(!t.is_landing(&t.rows().unwrap().rows()[3].key.clone()));
            let mut rows = t.rows().unwrap().rows().to_vec();
            rows.push(crate::demo_rows::row("sent", "user", ""));
            let view = view_of(t.scroller.read(cx));
            assert_eq!(t.anchor.on_rows(&rows, true, view), Target::Sent(rows.len() - 1));
        });
    }

    #[gpui::test]
    fn a_view_the_app_moved_for_a_new_width_still_takes_the_next_message(cx: &mut TestAppContext) {
        let transcript = cx.new(|cx| Transcript::demo_host_rows("s", cx));
        transcript.update(cx, |t, cx| {
            let mut rows = t.rows().unwrap().rows().to_vec();
            t.anchor.on_rows(&rows, true, view_of(t.scroller.read(cx)));
            t.land_on(3, cx);
            t.landed(cx);
            // Another width: the same line is at another offset.
            t.app_moves(AppMove::From, cx);
            t.scroller.update(cx, |s, cx| s.scroll_to_offset(ListOffset { item_ix: 3, offset_in_item: px(40.0) }, cx));
            t.app_moves(AppMove::To, cx);
            rows.push(crate::demo_rows::row("next", "user", ""));
            let view = view_of(t.scroller.read(cx));
            assert_eq!(t.anchor.on_rows(&rows, true, view), Target::Sent(rows.len() - 1));
        });
    }

    #[gpui::test]
    fn a_view_the_reader_had_scrolled_is_not_taken_for_parked_by_a_new_width(cx: &mut TestAppContext) {
        let transcript = cx.new(|cx| Transcript::demo_host_rows("s", cx));
        transcript.update(cx, |t, cx| {
            let mut rows = t.rows().unwrap().rows().to_vec();
            t.anchor.on_rows(&rows, true, view_of(t.scroller.read(cx)));
            t.scroller.update(cx, |s, cx| s.scroll_to_offset(ListOffset { item_ix: 2, offset_in_item: px(5.0) }, cx));
            t.app_moves(AppMove::From, cx);
            t.scroller.update(cx, |s, cx| s.scroll_to_offset(ListOffset { item_ix: 2, offset_in_item: px(40.0) }, cx));
            t.app_moves(AppMove::To, cx);
            rows.push(crate::demo_rows::row("next", "user", ""));
            let view = view_of(t.scroller.read(cx));
            assert_eq!(t.anchor.on_rows(&rows, true, view), Target::Stay);
        });
    }
}
