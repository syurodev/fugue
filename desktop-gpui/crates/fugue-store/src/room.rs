//! The empty room under a message that was just sent (FUG-656). The list clamps at its end, so a message with nothing
//! below it could not stand near the top. The last row is therefore at least as tall as what is left of the view under
//! the rows from the message on: a reply takes that room up as it grows, and the view does not move.
//!
//! The list gives no row heights, so each row from the message on tells its own when it is drawn. A height that may
//! have changed counts as nothing until then: room that is too tall for one frame is not seen, as the view is held,
//! while room that is too short would have the list clamp and move the message.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::Context;

use crate::hold::{near, view_of};
use crate::row_motion::Top;
use crate::transcript::Transcript;

/// The part of the window the list fills. A change of its width or of the zoom makes every known height wrong.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Port {
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

/// What the view keeps free above the message and under the last row.
#[derive(Clone, Copy, Debug)]
pub struct Margins {
    pub above: f32,
    pub under: f32,
}

pub struct Room {
    /// The row of the message.
    key: String,
    heights: RefCell<HashMap<String, f32>>,
    port: Cell<Port>,
    /// Where the view stands with the message near its top.
    place: Cell<Option<Top>>,
    /// Whether the view stood there when it was drawn last, and whether every row was laid out anew under it since: the
    /// list then moves by itself, which is not the reader leaving.
    stood: Cell<bool>,
    relaid: Cell<bool>,
    /// How far under the top of the view the message was drawn last, and when the view came to rest there.
    drawn_at: Cell<f32>,
    rests_at: Cell<f32>,
    /// The heights of the rows from the message to the one before the last, and whether all of them are known.
    before_last: Cell<(f32, bool)>,
    fits: Cell<bool>,
}

impl Room {
    fn new(key: String) -> Self {
        Self {
            key,
            heights: RefCell::default(),
            port: Cell::default(),
            place: Cell::new(None),
            stood: Cell::new(false),
            relaid: Cell::new(false),
            drawn_at: Cell::new(0.0),
            rests_at: Cell::new(0.0),
            before_last: Cell::new((0.0, true)),
            // The message alone: until something is drawn, nothing is below the view.
            fits: Cell::new(true),
        }
    }

    /// The list is about to be laid out in `port`.
    pub fn set_port(&self, port: Port) {
        let was = self.port.replace(port);
        if was.width != port.width || was.scale != port.scale {
            self.heights.borrow_mut().clear();
            self.relaid.set(self.stood.get());
        }
    }

    /// How tall the last row must be at least. `keys` are the rows from the message on. A reader who is elsewhere gets
    /// no room for a row that was never drawn: how much is missing under it is not known.
    fn last_row(&self, keys: &[&str], margins: Margins, stands: bool) -> f32 {
        let heights = self.heights.borrow();
        let Some((_, before)) = keys.split_last() else { return 0.0 };
        let known: Vec<f32> = before.iter().filter_map(|key| heights.get(*key).copied()).collect();
        let (sum, all) = (known.iter().sum::<f32>(), known.len() == before.len());
        self.before_last.set((sum, all));
        if !all && !stands {
            return 0.0;
        }
        (self.port.get().height - margins.above - margins.under - sum).max(0.0)
    }

    /// The row `key` was drawn, `height` tall without the room. True when another frame is needed for what follows.
    pub fn drew(&self, key: &str, top: f32, height: f32, last: bool, margins: Margins) -> bool {
        if key == self.key {
            self.drawn_at.set(top - self.port.get().top);
        }
        let was = self.heights.borrow_mut().insert(key.to_owned(), height);
        if !last {
            return was.is_none_or(|was| (was - height).abs() >= 0.5);
        }
        let (sum, all) = self.before_last.get();
        if !all {
            // Not known in this frame: the row that is missing tells its height in it, and asks for the next one.
            return false;
        }
        let fits = sum + height <= self.port.get().height - margins.above - margins.under;
        self.fits.replace(fits) != fits
    }

    /// The reader went elsewhere while the view was on its way to the message: nothing may take it back.
    pub(crate) fn let_go(&self) {
        self.relaid.set(false);
        self.stood.set(false);
    }

    /// The message is drawn away from where the view came to rest: a row above it was laid out anew.
    fn has_slipped(&self) -> bool {
        (self.drawn_at.get() - self.rests_at.get()).abs() >= 1.0
    }
}

/// What the view needs to draw a row from the sent message on.
pub struct RoomRow {
    pub room: Rc<Room>,
    pub last: bool,
    /// The least height of the last row; 0 for any other.
    pub min_height: f32,
}

impl Transcript {
    /// The message at `ix` was just sent: it goes near the top, with room under it.
    pub(crate) fn send_to(&mut self, ix: usize, cx: &mut Context<Self>) {
        let key = self.rows().and_then(|state| state.rows().get(ix)).map(|row| row.key.clone());
        self.room = key.clone().map(|key| Rc::new(Room::new(key)));
        match key {
            Some(key) if self.slides(cx) => self.slide_to(ix, key, cx),
            _ => self.land_on(ix, cx),
        }
    }

    /// The room, for the view to say where the list is.
    pub fn room(&self) -> Option<&Rc<Room>> {
        self.room.as_ref()
    }

    /// Whether the view stands with the sent message near its top, or is on its way there.
    fn stands_at_message(&self, cx: &Context<Self>) -> bool {
        let Some(room) = &self.room else { return false };
        self.is_landing(&room.key)
            || self.is_slid_to(&room.key)
            || room.relaid.get()
            || room.place.get().is_some_and(|place| near(place, view_of(self.scroller.read(cx)).top))
    }

    /// Whether everything from the sent message on is in view, so there is nothing to jump to.
    pub fn reply_fits(&self, cx: &Context<Self>) -> bool {
        self.stands_at_message(cx) && self.room.as_ref().is_some_and(|room| room.fits.get())
    }

    /// The room's part in drawing the row at `ix`; `None` for a row above the message. `stands` is asked once a draw.
    pub fn room_row(&self, ix: usize, margins: Margins, stands: bool) -> Option<RoomRow> {
        let (room, rows) = (self.room.as_ref()?, self.rows()?.rows());
        // The message is near the end, so the search from there is short.
        let start = rows.iter().rposition(|row| row.key == room.key)?;
        if ix < start {
            return None;
        }
        let last = ix + 1 == rows.len();
        let keys = || rows[start..].iter().map(|row| row.key.as_str()).collect::<Vec<_>>();
        let min_height = if last { room.last_row(&keys(), margins, stands) } else { 0.0 };
        Some(RoomRow { room: Rc::clone(room), last, min_height })
    }

    /// The view is about to be drawn: it is held at the message for as long as the reader leaves it there. Says whether
    /// it stands there.
    pub(crate) fn keep_at_message(&mut self, cx: &mut Context<Self>) -> bool {
        let stands = self.stands_at_message(cx);
        let Some(room) = self.room.clone() else { return false };
        room.stood.set(stands);
        if stands {
            if let Some(place) = room.place.get().filter(|_| !self.is_landing(&room.key)) {
                self.hold.keep(place);
            }
        } else if !room.before_last.get().1 {
            self.room = None;
        }
        stands
    }

    /// The message came to rest near the top.
    pub(crate) fn rest_at_message(&mut self, key: &str, top: Top) {
        let Some(room) = self.room.as_ref().filter(|room| room.key == key) else { return };
        room.place.set(Some(top));
        room.rests_at.set(room.drawn_at.get());
        self.hold.keep(top);
    }

    /// Rows were drawn with other heights than the room was made for.
    pub fn room_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// The rows above the message may have been laid out anew (another width or zoom): it goes back to its place.
    pub fn keep_message_place(&mut self, cx: &mut Context<Self>) {
        let Some(room) = self.room.clone().filter(|room| room.relaid.get() || room.has_slipped()) else { return };
        if self.is_landing(&room.key) || self.is_slid_to(&room.key) || !self.stands_at_message(cx) {
            return;
        }
        room.relaid.set(false);
        if let Some(ix) = self.rows().and_then(|state| state.rows().iter().rposition(|row| row.key == room.key)) {
            self.land_on(ix, cx);
        }
    }

    /// The rows at `changed` may have another height at the next draw.
    pub(crate) fn forget_heights(&self, changed: impl IntoIterator<Item = usize>, cx: &Context<Self>) {
        let Some(room) = self.room.as_ref().filter(|_| self.stands_at_message(cx)) else { return };
        let Some(rows) = self.rows().map(|state| state.rows()) else { return };
        let mut heights = room.heights.borrow_mut();
        for row in changed.into_iter().filter_map(|ix| rows.get(ix)) {
            heights.remove(&row.key);
        }
    }

    /// `dropped` rows went from the front or `prepended` came there, or the view is held at `held` after a change.
    pub(crate) fn message_place_moved(&self, dropped: usize, prepended: usize, held: Option<Top>) {
        let Some(room) = &self.room else { return };
        room.place.set(match (room.place.get(), held) {
            (Some(_), Some(top)) if self.hold.is_held() => Some(top),
            (place, _) => place.map(|at| Top { item_ix: at.item_ix.saturating_sub(dropped) + prepended, ..at }),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARGINS: Margins = Margins { above: 64.0, under: 12.0 };

    fn room(height: f32) -> Room {
        let room = Room::new("sent".into());
        room.set_port(Port { top: 0.0, width: 600.0, height, scale: 1.0 });
        room
    }

    #[test]
    fn the_last_row_fills_what_is_left_of_the_view() {
        let room = room(700.0);
        assert_eq!(room.last_row(&["sent"], MARGINS, true), 624.0);
        assert!(room.drew("sent", 64.0, 60.0, false, MARGINS));
        assert!(!room.drew("sent", 64.0, 60.0, false, MARGINS));
        assert_eq!(room.last_row(&["sent", "reply"], MARGINS, true), 564.0);
        room.drew("reply", 124.0, 900.0, false, MARGINS);
        assert_eq!(room.last_row(&["sent", "reply", "more"], MARGINS, true), 0.0);
    }

    #[test]
    fn a_row_never_drawn_counts_as_nothing_at_the_message_and_ends_the_room_elsewhere() {
        let room = room(700.0);
        room.drew("sent", 64.0, 60.0, false, MARGINS);
        assert_eq!(room.last_row(&["sent", "work", "reply"], MARGINS, true), 564.0);
        assert_eq!(room.last_row(&["sent", "work", "reply"], MARGINS, false), 0.0);
        assert!(!room.before_last.get().1);
    }

    #[test]
    fn a_new_width_brings_the_message_back_only_if_the_view_stood_there() {
        let room = room(700.0);
        room.set_port(Port { width: 500.0, ..room.port.get() });
        assert!(!room.relaid.get());
        room.stood.set(true);
        room.set_port(Port { height: 500.0, ..room.port.get() });
        assert!(!room.relaid.get());
        room.set_port(Port { scale: 1.25, ..room.port.get() });
        assert!(room.relaid.get());
    }

    #[test]
    fn another_width_or_zoom_forgets_the_heights_and_another_height_does_not() {
        let room = room(700.0);
        room.drew("sent", 64.0, 60.0, false, MARGINS);
        room.set_port(Port { height: 500.0, ..room.port.get() });
        assert_eq!(room.last_row(&["sent", "reply"], MARGINS, true), 364.0);
        room.set_port(Port { width: 500.0, ..room.port.get() });
        assert_eq!(room.last_row(&["sent", "reply"], MARGINS, true), 424.0);
    }

    #[gpui::test]
    fn a_second_message_takes_the_room(cx: &mut gpui::TestAppContext) {
        let transcript = gpui::AppContext::new(cx, |cx| Transcript::demo_host_rows("s", cx));
        transcript.update(cx, |t, cx| {
            assert!(t.room().is_none(), "a session that was opened has no empty room");
            t.send_to(0, cx);
            t.landed(cx);
            assert!(t.room_row(1, MARGINS, true).is_some());
            t.send_to(3, cx);
            assert!(t.room_row(1, MARGINS, true).is_none());
            assert!(t.room_row(3, MARGINS, true).is_some());
        });
    }

    #[test]
    fn a_reply_fits_until_it_is_taller_than_the_room() {
        let room = room(700.0);
        room.drew("sent", 64.0, 60.0, false, MARGINS);
        room.last_row(&["sent", "reply"], MARGINS, true);
        assert!(!room.drew("reply", 124.0, 564.0, true, MARGINS));
        assert!(room.drew("reply", 124.0, 565.0, true, MARGINS));
        assert!(!room.fits.get());
    }

    #[test]
    fn a_height_that_is_not_known_yet_changes_nothing_about_the_fit() {
        let room = room(700.0);
        room.last_row(&["sent", "reply"], MARGINS, true);
        assert!(!room.drew("reply", 124.0, 100.0, true, MARGINS));
        assert!(room.fits.get(), "the button would show for one frame");
    }
}
