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

    /// The row asked for the room above it and the list has moved: the view is parked where it stands now. The list
    /// moved inside a draw, which tells no one, so another draw is asked for: it reads the place again (an older page
    /// is loaded from there).
    pub fn landed(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.landing.take() {
            let top = view_of(self.scroller.read(cx)).top;
            self.anchor.parked(top);
            self.rest_at_message(&key, top);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};

    use super::*;
    use crate::hold::scroll_to;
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
}
