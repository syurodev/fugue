//! Keeps the reader's place when a transcript changes width: a slot opens, closes or is dragged, or the window is
//! resized. The text wraps again, and the list on its own keeps a pixel offset, which is then another line.
//!
//! A view at its end stays at its end. Any other keeps one point of one row at its height on screen: the point last
//! pressed, else the top of the view. The point is held as a share of its row's height. Nothing here asks for a frame
//! while the width stays the same.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, App, Bounds, Entity, EntityId, ListOffset, Pixels, Window};
use gpui_component::message_scroller::MessageScrollerState;
use ui_kit::screen_px;

#[derive(Clone, Default)]
pub(crate) struct KeepPlace(Rc<RefCell<Seen>>);

/// What the last frame showed.
#[derive(Default)]
struct Seen {
    list: Option<EntityId>,
    width: f32,
    at_end: bool,
    top: Option<ListOffset>,
    count: usize,
    rows: Vec<Row>,
    press: Option<Press>,
    wanted: Option<Wanted>,
}

#[derive(Clone, Copy)]
struct Row {
    ix: usize,
    top: f32,
    height: f32,
}

/// Where the pointer went down, and the view's top then: once a frame shows another top, the point is dropped.
#[derive(Clone, Copy)]
struct Press {
    y: f32,
    top: ListOffset,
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
}

fn same(a: ListOffset, b: ListOffset) -> bool {
    a.item_ix == b.item_ix && f32::from(a.offset_in_item - b.offset_in_item).abs() < 1.0
}

impl Seen {
    /// The point to keep in a list at `bounds`: the pressed one while its row is in view, else the top of the view.
    fn point(&self, bounds: Bounds<Pixels>) -> Option<Wanted> {
        let (top, height) = (f32::from(bounds.top()), f32::from(bounds.size.height));
        let at = |y: f32| self.rows.iter().find(|r| r.height > 0.0 && r.top <= y && y < r.top + r.height);
        let (y, row, pressed) = match self.press.and_then(|p| at(p.y).map(|row| (p.y, row))) {
            Some((y, row)) => (y, row, true),
            None => (top, at(top)?, false),
        };
        Some(Wanted { ix: row.ix, share: (y - row.top) / row.height, below: y - top, top, height, pressed })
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
        Some(Wanted { ix: now.item_ix, share, below: 0.0, top, height, pressed: false })
    }
}

impl KeepPlace {
    /// The pointer went down at `y` in the transcript.
    pub(crate) fn press(&self, y: Pixels, scroller: &Entity<MessageScrollerState>, cx: &App) {
        let top = scroller.read(cx).logical_scroll_top();
        self.0.borrow_mut().press = Some(Press { y: f32::from(y), top });
    }

    /// Stands before the list, over the same bounds, so the list is laid out with what it set. `end` takes a view that
    /// stood at its end back there.
    pub(crate) fn before(&self, scroller: Entity<MessageScrollerState>, end: impl Fn(&mut App) + 'static) -> impl IntoElement {
        let seen = self.0.clone();
        let tell = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            let width = f32::from(bounds.size.width);
            let (at_end, wanted) = {
                let mut seen = seen.borrow_mut();
                let list = Some(scroller.entity_id());
                let state = scroller.read(cx);
                let (now, count) = (state.logical_scroll_top(), state.item_count());
                // The list lays out again at any other width, however little it differs.
                let changed = seen.list == list && seen.width > 0.0 && seen.width != width;
                // A scroll since the last draw: what that draw showed is not where the reader is.
                let moved = !state.is_following_tail() && !seen.top.is_some_and(|then| same(then, now));
                let at_end = seen.at_end && !moved;
                let wanted = match (changed && !at_end, moved) {
                    (false, _) => None,
                    (true, false) => seen.point(bounds),
                    (true, true) => seen.moved_to(now, count, bounds),
                };
                (seen.list, seen.width, seen.wanted) = (list, width, wanted);
                seen.rows.clear();
                (changed && at_end, wanted)
            };
            if at_end {
                end(cx);
            }
            // The row of the point is laid out first, and says below where the view goes.
            if let Some(wanted) = wanted {
                let top = ListOffset { item_ix: wanted.ix, offset_in_item: screen_px(0.0) };
                scroller.update(cx, |s, cx| s.scroll_to_offset(top, cx));
            }
        };
        canvas(tell, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
    }

    /// `drawn`, the row at `ix`, telling where it was laid out.
    pub(crate) fn row(&self, ix: usize, drawn: AnyElement, scroller: Entity<MessageScrollerState>) -> AnyElement {
        let seen = self.0.clone();
        let tell = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let (top, height) = (f32::from(bounds.top()), f32::from(bounds.size.height));
            let wanted = {
                let mut seen = seen.borrow_mut();
                seen.rows.retain(|r| r.ix != ix);
                seen.rows.push(Row { ix, top, height });
                // Taken once: the list lays out a second time for what is asked here.
                let wanted = seen.wanted.filter(|w| w.ix == ix);
                if let Some(wanted) = wanted {
                    seen.wanted = None;
                    if wanted.pressed {
                        // The same point, for the next step of a drag; `after` says where the view's top came to be.
                        seen.press = Some(Press { y: wanted.top + wanted.below, top: ListOffset::default() });
                        seen.top = None;
                    }
                }
                wanted
            };
            let Some(wanted) = wanted else { return };
            let view_top = top + wanted.share * height - wanted.below;
            let by = view_top - wanted.top;
            if by.abs() < 0.5 {
                return;
            }
            let edge = if by < 0.0 { view_top } else { view_top + wanted.height };
            let (from, to) = if by < 0.0 { (edge, edge) } else { (wanted.top, edge) };
            window.request_autoscroll(Bounds::from_corners(
                gpui::point(bounds.left(), screen_px(from)),
                gpui::point(bounds.right(), screen_px(to)),
            ));
            // The list goes back to its end when what is under the row has become short. It is being laid out now, so
            // it is told once the frame is done.
            let offset = ListOffset { item_ix: ix, offset_in_item: screen_px((view_top - top).max(0.0)) };
            let scroller = scroller.clone();
            cx.defer(move |cx| {
                scroller.update(cx, |s, cx| {
                    if s.is_following_tail() {
                        s.scroll_to_offset(offset, cx);
                    }
                })
            });
        };
        let probe = canvas(tell, |_, _, _, _| {}).absolute().top_0().left_0().size_full();
        div().relative().w_full().child(drawn).child(probe).into_any_element()
    }

    /// Stands after the list: what it came to show.
    pub(crate) fn after(&self, scroller: Entity<MessageScrollerState>) -> impl IntoElement {
        let seen = self.0.clone();
        let tell = move |_: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            let state = scroller.read(cx);
            let (at_end, top, count) = (!state.is_scrolled_up(), state.logical_scroll_top(), state.item_count());
            let mut seen = seen.borrow_mut();
            // A press put back by a new width has no place yet and takes this one; any other goes when the view moved.
            let placed = seen.top.is_some();
            seen.press = seen.press.and_then(|press| match placed {
                false => Some(Press { top, ..press }),
                true => same(press.top, top).then_some(press),
            });
            (seen.at_end, seen.top, seen.count) = (at_end, Some(top), count);
        };
        canvas(tell, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
    }
}
