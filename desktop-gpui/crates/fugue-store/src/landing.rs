//! The view goes to a user message and keeps some of the item before it in sight (FUG-645). How tall that item is, is
//! known only once the list is laid out, so the row itself asks for the room above it the first time it is drawn there
//! (`trow.rs`); until then this holds which row that is.

use gpui::Context;

use crate::hold::view_of;
use crate::transcript::Transcript;

impl Transcript {
    /// The composer is about to send into the running turn (`true`) or to start one: the first is followed at the end of
    /// the list, the second lands near its top.
    pub fn expect_steered(&mut self, steered: bool) {
        self.anchor.expect_steered(steered);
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
    use crate::hold::{scroll_to, AppMove};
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
