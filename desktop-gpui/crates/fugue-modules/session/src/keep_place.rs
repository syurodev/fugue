//! Keeps the reader's place when a transcript is laid out at another width: a slot opens or closes beside it, or the
//! window is resized. A list keeps its place as an offset in pixels into the row at its top, and every row wraps again
//! at another width, so in a long message that offset is another line.
//!
//! One keeper decides what a frame at another width keeps (`Seen::keeper`): the room under a just-sent message, then
//! the last pressed point, then the end of a view that stood there, then the top of the view. A point is held as a share
//! of its row's height. Nothing here asks for a frame while the width stays the same.

use std::cell::RefCell;
use std::rc::Rc;

use fugue_store::AppMove;
use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, App, Bounds, Entity, EntityId, ListOffset, Pixels, Window};
use gpui_component::message_scroller::MessageScrollerState;
use ui_kit::{px, screen_px};

/// A pressed point this near the top of a view at its end has as good as left it: about a line of text.
const LINE: f32 = 24.0;

#[derive(Clone, Default)]
pub(crate) struct KeepPlace(Rc<RefCell<Seen>>);

/// What was drawn last, and what the frame being drawn still has to put back.
#[derive(Default)]
struct Seen {
    list: Option<EntityId>,
    width: f32,
    /// The view stood at its end.
    at_end: bool,
    top: Option<ListOffset>,
    count: usize,
    rows: Vec<Row>,
    press: Option<Press>,
    wanted: Option<Wanted>,
    told: Option<Told>,
}

/// Tells the list's store that the app moves its view, and takes a view back to its end.
type Told = Rc<dyn Fn(AppMove, &mut App)>;

#[derive(Clone, Copy)]
struct Row {
    ix: usize,
    top: f32,
    height: f32,
}

/// The point of a row the pointer went down on, and the view then. It is dropped once the reader moves the view, or a
/// followed reply carries it out.
#[derive(Clone, Copy)]
struct Press {
    ix: usize,
    share: f32,
    top: ListOffset,
    at_end: bool,
}

/// The point to put back: `share` of the height of row `ix`, `below` the top of the view.
#[derive(Clone, Copy)]
struct Wanted {
    ix: usize,
    share: f32,
    below: f32,
    /// Where the list is. It has no padding of its own: the Kit puts it on the rows.
    top: f32,
    height: f32,
    pressed: bool,
    /// For a pressed point in a view that stood at its end: the height drawn under its row then.
    under: Option<f32>,
}

/// Who decides a frame at another width.
enum Keeper {
    /// The sent message (FUG-656): its own keeper has placed the view.
    Room,
    /// A point of a row. For a pressed point in a view at its end, the end still wins if it shows the point.
    Point(Wanted),
    End,
    Nothing,
}

fn same(a: ListOffset, b: ListOffset) -> bool {
    a.item_ix == b.item_ix && f32::from(a.offset_in_item - b.offset_in_item).abs() < 1.0
}

impl Seen {
    /// The one place that chooses. `moved` has the view's place now and the number of rows: the reader scrolled, or rows
    /// came in above, since the last draw, so what that draw showed is not where they are.
    fn keeper(&self, room: bool, moved: Option<(ListOffset, usize)>, bounds: Bounds<Pixels>) -> Keeper {
        let found = |wanted: Option<Wanted>| wanted.map_or(Keeper::Nothing, Keeper::Point);
        match moved {
            _ if room => Keeper::Room,
            Some((now, count)) => found(self.moved_to(now, count, bounds)),
            None => match self.pressed_point(bounds) {
                Some(wanted) => Keeper::Point(wanted),
                None if self.at_end => Keeper::End,
                None => found(self.top_point(bounds)),
            },
        }
    }

    /// Where the pressed point was drawn.
    fn drawn_at(&self, press: Press) -> Option<f32> {
        self.rows.iter().find(|r| r.ix == press.ix && r.height > 0.0).map(|r| r.top + press.share * r.height)
    }

    fn pressed_point(&self, bounds: Bounds<Pixels>) -> Option<Wanted> {
        let (top, height) = (f32::from(bounds.top()), f32::from(bounds.size.height));
        let press = self.press?;
        let row = self.rows.iter().find(|r| r.ix == press.ix && r.height > 0.0)?;
        let y = row.top + press.share * row.height;
        if y < top || y >= top + height {
            return None;
        }
        // A view that became lower has the point at its bottom.
        let below = (y - top).min((height - f32::from(px(LINE))).max(0.0));
        let under = self.at_end.then_some(top + height - (row.top + row.height));
        Some(Wanted { ix: press.ix, share: press.share, below, top, height, pressed: true, under })
    }

    fn top_point(&self, bounds: Bounds<Pixels>) -> Option<Wanted> {
        let (top, height) = (f32::from(bounds.top()), f32::from(bounds.size.height));
        let row = self.rows.iter().find(|r| r.height > 0.0 && r.top <= top && top < r.top + r.height)?;
        let share = (top - row.top) / row.height;
        Some(Wanted { ix: row.ix, share, below: 0.0, top, height, pressed: false, under: None })
    }

    /// The top of a list that moved since the last draw, by a scroll or by rows put in above: `now` says where the view
    /// is, and the last draw only how tall that row was.
    fn moved_to(&self, now: ListOffset, count: usize, bounds: Bounds<Pixels>) -> Option<Wanted> {
        let then = self.top?;
        // Rows put in above give the row at the top another number and leave its offset.
        let drawn_as = match count == self.count {
            true => now.item_ix,
            false if then.offset_in_item == now.offset_in_item => then.item_ix,
            false => return None,
        };
        let row = self.rows.iter().find(|r| r.ix == drawn_as && r.height > 0.0)?;
        let share = (f32::from(now.offset_in_item) / row.height).min(1.0);
        let (top, height) = (f32::from(bounds.top()), f32::from(bounds.size.height));
        Some(Wanted { ix: now.item_ix, share, below: 0.0, top, height, pressed: false, under: None })
    }
}

impl KeepPlace {
    /// The pointer went down at `y` in the transcript.
    pub(crate) fn press(&self, y: Pixels, scroller: &Entity<MessageScrollerState>, cx: &App) {
        let state = scroller.read(cx);
        let (top, at_end) = (state.logical_scroll_top(), !state.is_scrolled_up());
        let (y, mut seen) = (f32::from(y), self.0.borrow_mut());
        let row = seen.rows.iter().find(|r| r.height > 0.0 && r.top <= y && y < r.top + r.height);
        let press = row.map(|r| Press { ix: r.ix, share: (y - r.top) / r.height, top, at_end });
        seen.press = press;
    }

    /// Stands before the list, over the same bounds, so the list is laid out with what it set. `room`: the view stands
    /// at a message that was just sent.
    pub(crate) fn before(
        &self,
        scroller: Entity<MessageScrollerState>,
        room: bool,
        told: impl Fn(AppMove, &mut App) + 'static,
    ) -> impl IntoElement {
        let seen = self.0.clone();
        seen.borrow_mut().told = Some(Rc::new(told));
        let tell = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            let width = f32::from(bounds.size.width);
            let (keeper, told) = {
                let mut seen = seen.borrow_mut();
                let list = Some(scroller.entity_id());
                let state = scroller.read(cx);
                let (now, count) = (state.logical_scroll_top(), state.item_count());
                // The list lays out again at any other width, however little it differs.
                let changed = seen.list == list && seen.width > 0.0 && seen.width != width;
                let moved = !state.is_following_tail() && !seen.top.is_some_and(|then| same(then, now));
                let keeper = match changed {
                    true => seen.keeper(room, moved.then_some((now, count)), bounds),
                    false => Keeper::Nothing,
                };
                (seen.list, seen.width) = (list, width);
                seen.wanted = match keeper {
                    Keeper::Point(wanted) => Some(wanted),
                    _ => None,
                };
                seen.rows.clear();
                (keeper, seen.told.clone())
            };
            let Some(told) = told else { return };
            match keeper {
                // Before the list is laid out, so this frame already shows the end.
                Keeper::End => told(AppMove::End, cx),
                // Laid out from that row, so the row is measured and says where in it the point is now.
                Keeper::Point(wanted) => {
                    told(AppMove::From, cx);
                    let offset = ListOffset { item_ix: wanted.ix, offset_in_item: screen_px(0.0) };
                    scroller.update(cx, |s, cx| s.scroll_to_offset(offset, cx));
                }
                Keeper::Room | Keeper::Nothing => {}
            }
        };
        canvas(tell, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
    }

    /// `drawn`, the row at `ix`, which says where it was put.
    pub(crate) fn row(&self, ix: usize, drawn: AnyElement, scroller: Entity<MessageScrollerState>) -> AnyElement {
        let seen = self.0.clone();
        let tell = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let (top, height) = (f32::from(bounds.top()), f32::from(bounds.size.height));
            let (wanted, told) = {
                let mut seen = seen.borrow_mut();
                seen.rows.push(Row { ix, top, height });
                let wanted = seen.wanted.take_if(|wanted| wanted.ix == ix);
                // The press holds for the next step of a drag; `after` says where the view's top came to be.
                if wanted.is_some_and(|w| w.pressed) {
                    seen.top = None;
                }
                (wanted, seen.told.clone())
            };
            let Some((wanted, told)) = wanted.zip(told) else { return };
            let line = f32::from(px(LINE));
            // The rows under this one are taken to keep their height: the end of a transcript is its last message.
            let ends = wanted.under.is_some_and(|under| (1.0 - wanted.share) * height + under <= wanted.height - line);
            // For the end, ask for less than there is under the point: the list stops at its end, and follows again.
            let below = if ends { line } else { wanted.below };
            let view_top = top + wanted.share * height - below;
            let by = view_top - wanted.top;
            if by.abs() >= 0.5 {
                // The list takes a request only from outside its bounds, so one that moves down asks with a height.
                let (from, to) = if by < 0.0 { (view_top, view_top) } else { (wanted.top, view_top + wanted.height) };
                let corner = |y: f32| gpui::point(bounds.left(), screen_px(y));
                window.request_autoscroll(Bounds::from_corners(corner(from), corner(to)));
            }
            let scroller = scroller.clone();
            // After this layout, which holds the list.
            cx.defer(move |cx| {
                // A press stopped the follow and holds the place: the end lets both go.
                if ends {
                    return told(AppMove::End, cx);
                }
                scroller.update(cx, |s, cx| {
                    // A list laid out at its end starts to follow again: stopped where it is, it does not move.
                    if s.is_following_tail() {
                        let offset = ListOffset { item_ix: ix, offset_in_item: screen_px((view_top - top).max(0.0)) };
                        s.scroll_to_offset(offset, cx);
                    }
                });
                told(AppMove::To, cx);
            });
        };
        let probe = canvas(tell, |_, _, _, _| {}).absolute().top_0().left_0().size_full();
        div().relative().w_full().child(drawn).child(probe).into_any_element()
    }

    /// Stands after the list: what this frame showed is what the next width starts from.
    pub(crate) fn after(&self, scroller: Entity<MessageScrollerState>) -> impl IntoElement {
        let seen = self.0.clone();
        let tell = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            let state = scroller.read(cx);
            let (at_end, top, count) = (!state.is_scrolled_up(), state.logical_scroll_top(), state.item_count());
            let following = state.is_following_tail();
            let mut seen = seen.borrow_mut();
            (seen.at_end, seen.count) = (at_end, count);
            // A press put back by a new width has no place yet and takes this one.
            let placed = seen.top.is_some();
            seen.press = seen.press.and_then(|press| {
                // Under a followed reply the top moves by itself: the point is kept for as long as it is in view.
                let kept = !placed
                    || match following && press.at_end {
                        true => seen.drawn_at(press).is_some_and(|y| y >= f32::from(bounds.top())),
                        false => same(press.top, top),
                    };
                kept.then_some(Press { top, ..press })
            });
            seen.top = Some(top);
        };
        canvas(tell, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
    }
}
