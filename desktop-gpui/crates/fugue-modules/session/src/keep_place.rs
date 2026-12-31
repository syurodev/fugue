//! Keeps the reader's place when a transcript is laid out at another width: a slot opens or closes beside it, or the
//! window is resized. A list keeps its place as an offset in pixels into the row at its top, and every row wraps again
//! at another width, so in a long message that offset is another line.
//!
//! One keeper decides what a frame at another width keeps (`Seen::keeper`): the room under a just-sent message, then
//! the last pressed point, then the end of a view that stood there, then the top of the view. A point is held as a share
//! of its row's height. Nothing here asks for a frame while the width stays the same.
//!
//! A long row is laid out once a frame: the list is told to lay out from about the right place, and what the row then
//! says is made good by moving it where it is drawn (`probed`), not by a second layout.

use std::cell::RefCell;
use std::rc::Rc;

use fugue_store::{near, AppMove};
use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, App, Bounds, Entity, EntityId, ListOffset, Pixels, Window};
use gpui_component::message_scroller::MessageScrollerState;
use ui_kit::{px, screen_px};

use crate::probed::probed;

/// A pressed point this near the top of a view at its end has as good as left it: about a line of text.
const LINE: f32 = 24.0;

#[derive(Clone, Default)]
pub(crate) struct KeepPlace(Rc<RefCell<Seen>>);

/// What was drawn last, and what the frame being drawn still has to put back.
#[derive(Default)]
struct Seen {
    list: Option<EntityId>,
    width: f32,
    /// How far up the rows of this frame are drawn from where the list laid them out.
    up: f32,
    /// The view stood at its end.
    at_end: bool,
    top: Option<ListOffset>,
    count: usize,
    rows: Vec<Row>,
    press: Option<Press>,
    wanted: Option<Put>,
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
    /// How far under the view's top it was put last.
    below: Option<f32>,
}

/// The point to put back: `share` of the height of row `ix`, `below` the top of the view.
#[derive(Clone, Copy)]
struct Wanted {
    ix: usize,
    share: f32,
    below: f32,
    pressed: bool,
}

/// Who decides a frame at another width.
enum Keeper {
    /// The sent message (FUG-656): its own keeper has placed the view.
    Room,
    /// A point of a row.
    Point(Wanted),
    /// The end. The pressed point wins over it if the end does not show it.
    End(Option<Wanted>),
    Nothing,
}

/// The row being put back, and the list it is in.
#[derive(Clone, Copy)]
struct Put {
    wanted: Wanted,
    /// The list has no padding of its own: the Kit puts it on the rows.
    top: f32,
    bottom: f32,
    /// The view was told to show its end.
    end: bool,
}

impl Seen {
    /// The one place that chooses. `moved` has the view's place now and the number of rows: the reader scrolled, or rows
    /// came in above, since the last draw, so what that draw showed is not where they are.
    fn keeper(&self, room: bool, moved: Option<(ListOffset, usize)>, bounds: Bounds<Pixels>) -> Keeper {
        let found = |wanted: Option<Wanted>| wanted.map_or(Keeper::Nothing, Keeper::Point);
        match moved {
            _ if room => Keeper::Room,
            Some((now, count)) => found(self.moved_to(now, count, f32::from(bounds.top()))),
            None => match self.pressed_point(bounds) {
                pressed if self.at_end => Keeper::End(pressed),
                Some(wanted) => Keeper::Point(wanted),
                None => found(self.top_point(bounds)),
            },
        }
    }

    /// Where to have the list lay out from for `wanted`: the row that was at the top, about where the view will be in it.
    /// Text takes more height the narrower it is, which `ratio`, the old width over the new, stands for.
    fn anchor(&self, wanted: Wanted, ratio: f32, bounds: Bounds<Pixels>) -> ListOffset {
        let top = f32::from(bounds.top());
        let row = |ix| self.rows.iter().find(|r| r.ix == ix && r.height > 0.0);
        let first = self.rows.iter().find(|r| r.height > 0.0 && r.top <= top && top < r.top + r.height);
        let Some(first) = first.or_else(|| row(wanted.ix)) else {
            return ListOffset { item_ix: wanted.ix, offset_in_item: screen_px(0.0) };
        };
        let offset = match first.ix == wanted.ix {
            true => wanted.share * first.height * ratio - wanted.below,
            false => (top - first.top) * ratio,
        };
        ListOffset { item_ix: first.ix, offset_in_item: screen_px(offset.max(0.0)) }
    }

    /// Where the pressed point was drawn.
    fn drawn_at(&self, press: Press) -> Option<f32> {
        self.rows.iter().find(|r| r.ix == press.ix && r.height > 0.0).map(|r| r.top + press.share * r.height)
    }

    fn pressed_point(&self, bounds: Bounds<Pixels>) -> Option<Wanted> {
        let (top, height) = (f32::from(bounds.top()), f32::from(bounds.size.height));
        let press = self.press?;
        let y = self.drawn_at(press)?;
        if y < top || y >= top + height {
            return None;
        }
        // Read back from the drawing it would creep by each step's rounding. A lower view has the point at its bottom.
        let below =
            press.below.filter(|below| (below - (y - top)).abs() <= 1.0).unwrap_or(y - top).min((height - f32::from(px(LINE))).max(0.0));
        Some(Wanted { ix: press.ix, share: press.share, below, pressed: true })
    }

    fn top_point(&self, bounds: Bounds<Pixels>) -> Option<Wanted> {
        let top = f32::from(bounds.top());
        let row = self.rows.iter().find(|r| r.height > 0.0 && r.top <= top && top < r.top + r.height)?;
        let share = (top - row.top) / row.height;
        Some(Wanted { ix: row.ix, share, below: 0.0, pressed: false })
    }

    /// The top of a list that moved since the last draw, by a scroll or by rows put in above: `now` says where the view
    /// is, and the last draw only how tall that row was.
    fn moved_to(&self, now: ListOffset, count: usize, list_top: f32) -> Option<Wanted> {
        let then = self.top?;
        // Rows put in above give the row at the top another number and leave its offset.
        let drawn_as = match count == self.count {
            true => now.item_ix,
            false if then.offset_in_item == now.offset_in_item => then.item_ix,
            false => return None,
        };
        let row = self.rows.iter().find(|r| r.ix == drawn_as && r.height > 0.0)?;
        // Within the row that was at the top, counted from what was drawn: an offset has the row's padding in it.
        let into = match drawn_as == then.item_ix {
            true => list_top - row.top + f32::from(now.offset_in_item - then.offset_in_item),
            false => f32::from(now.offset_in_item),
        };
        let share = into / row.height;
        Some(Wanted { ix: now.item_ix, share, below: 0.0, pressed: false })
    }

    /// Rows put in or dropped in front give the pressed row another number; the view's top keeps its offset. A followed
    /// reply moves the top on as well, by rows added at the other end.
    fn follow_front(&mut self, now: ListOffset, count: usize, following: bool) {
        if following {
            return;
        }
        let by = count as isize - self.count as isize;
        let Some(press) = self.press.as_mut() else { return };
        let shifted = press.top.item_ix.checked_add_signed(by).zip(press.ix.checked_add_signed(by));
        if let Some((top, ix)) = shifted.filter(|(top, _)| by != 0 && *top == now.item_ix && press.top.offset_in_item == now.offset_in_item)
        {
            (press.top.item_ix, press.ix) = (top, ix);
        }
    }
}

impl KeepPlace {
    /// `column`, which holds a list that `list` draws, with the keeper around it: it hears the pointer go down, and
    /// stands before and after the list. `room` and `told` as for `before`.
    pub(crate) fn around<E: InteractiveElement + ParentElement>(
        &self,
        column: E,
        list: &Entity<MessageScrollerState>,
        room: bool,
        told: impl Fn(AppMove, &mut App) + 'static,
        body: impl IntoElement,
    ) -> E {
        let (pressed, pressed_list) = (self.clone(), list.clone());
        column
            .capture_any_mouse_down(move |event, _, cx| pressed.press(event.position.y, &pressed_list, cx))
            .child(self.before(list.clone(), room, told))
            .child(body)
            .child(self.after(list.clone()))
    }

    /// The pointer went down at `y` in the transcript.
    fn press(&self, y: Pixels, scroller: &Entity<MessageScrollerState>, cx: &App) {
        let state = scroller.read(cx);
        let (top, at_end) = (state.logical_scroll_top(), !state.is_scrolled_up());
        let (y, mut seen) = (f32::from(y), self.0.borrow_mut());
        let row = seen.rows.iter().find(|r| r.height > 0.0 && r.top <= y && y < r.top + r.height);
        let press = row.map(|r| Press { ix: r.ix, share: (y - r.top) / r.height, top, at_end, below: None });
        seen.press = press;
    }

    /// Stands before the list, over the same bounds, so the list is laid out with what it set. `room`: the view stands
    /// at a message that was just sent.
    fn before(&self, scroller: Entity<MessageScrollerState>, room: bool, told: impl Fn(AppMove, &mut App) + 'static) -> impl IntoElement {
        let seen = self.0.clone();
        seen.borrow_mut().told = Some(Rc::new(told));
        let tell = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            let width = f32::from(bounds.size.width);
            let (keeper, anchor, told) = {
                let mut seen = seen.borrow_mut();
                let list = Some(scroller.entity_id());
                let state = scroller.read(cx);
                let (now, count) = (state.logical_scroll_top(), state.item_count());
                // The list lays out again at any other width, however little it differs.
                let changed = seen.list == list && seen.width > 0.0 && seen.width != width;
                // A follow keeps the top at the end by itself: it moved the view only if the last draw was not there, as
                // after a jump to the end.
                let moved = match state.is_following_tail() {
                    true => !seen.at_end,
                    false => !seen.top.is_some_and(|then| near(then.into(), now.into())),
                };
                let keeper = match changed {
                    true => seen.keeper(room, moved.then_some((now, count)), bounds),
                    false => Keeper::Nothing,
                };
                let (wanted, end) = match keeper {
                    Keeper::Point(wanted) => (Some(wanted), false),
                    Keeper::End(wanted) => (wanted, true),
                    Keeper::Room | Keeper::Nothing => (None, false),
                };
                let anchor = wanted.filter(|_| !end).map(|w| match moved {
                    true => now,
                    false => seen.anchor(w, seen.width / width, bounds),
                });
                let (top, bottom) = (f32::from(bounds.top()), f32::from(bounds.bottom()));
                seen.wanted = wanted.map(|wanted| Put { wanted, top, bottom, end });
                (seen.list, seen.width, seen.up) = (list, width, 0.0);
                if let Some((w, press)) = wanted.filter(|w| w.pressed).zip(seen.press.as_mut()) {
                    press.below = Some(w.below);
                }
                seen.rows.clear();
                (keeper, anchor, seen.told.clone())
            };
            let Some(told) = told else { return };
            match keeper {
                // Before the list is laid out, so this frame already shows the end.
                Keeper::End(pressed) => {
                    if pressed.is_some() {
                        told(AppMove::From, cx);
                    }
                    told(AppMove::End, cx);
                }
                Keeper::Point(_) => {
                    told(AppMove::From, cx);
                    if let Some(anchor) = anchor {
                        scroller.update(cx, |s, cx| s.scroll_to_offset(anchor, cx));
                    }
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
            let (put, told, up) = {
                let mut seen = seen.borrow_mut();
                let put = seen.wanted.take_if(|put| put.wanted.ix == ix);
                // The press holds for the next step of a drag; `after` says where the view's top came to be.
                if put.is_some_and(|put| put.wanted.pressed) {
                    seen.top = None;
                }
                (put, seen.told.clone(), seen.up)
            };
            // How far up this row, and all after it, are drawn.
            let mut up = up;
            if let Some((put, told)) = put.zip(told) {
                let Put { wanted, top: list_top, bottom, end } = put;
                let point = top + wanted.share * height;
                // How much of the row is then above the top of the view.
                let offset = point - wanted.below - top;
                let by = point - wanted.below - list_top;
                let needed = match end {
                    // The end shows the pressed point: the view stays there.
                    true => point < list_top + f32::from(px(LINE)) && by < 0.0,
                    false => by.abs() >= 0.5,
                };
                if needed {
                    let first = top <= list_top + 0.5;
                    // No hole: the moved row reaches past both edges. Down, at the end, rows only leave the view.
                    let covers = end || (offset >= -0.5 && top + height - by >= bottom - 0.5);
                    if first && covers {
                        up = if end { by.max(top - list_top) } else { by };
                        seen.borrow_mut().up = up;
                        put_at(seen.clone(), scroller.clone(), Some((ix, up)), told, cx);
                    } else if !end {
                        // The list takes a request only from outside its bounds, so one that moves down asks with a
                        // height.
                        let view_top = point - wanted.below;
                        let (from, to) = if by < 0.0 { (view_top, view_top) } else { (list_top, view_top + bottom - list_top) };
                        let corner = |y: f32| gpui::point(bounds.left(), screen_px(y));
                        window.request_autoscroll(Bounds::from_corners(corner(from), corner(to)));
                        put_at(seen.clone(), scroller.clone(), None, told, cx);
                    }
                } else if !end {
                    put_at(seen.clone(), scroller.clone(), None, told, cx);
                }
            }
            let mut seen = seen.borrow_mut();
            seen.rows.retain(|r| r.ix != ix);
            seen.rows.push(Row { ix, top: top - up, height });
            screen_px(up)
        };
        probed(div().w_full().child(drawn), tell).into_any_element()
    }

    /// Stands after the list: what this frame showed is what the next width starts from.
    fn after(&self, scroller: Entity<MessageScrollerState>) -> impl IntoElement {
        let seen = self.0.clone();
        let tell = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            let state = scroller.read(cx);
            let (at_end, top, count) = (!state.is_scrolled_up(), state.logical_scroll_top(), state.item_count());
            let following = state.is_following_tail();
            let mut seen = seen.borrow_mut();
            seen.follow_front(top, count, following);
            (seen.at_end, seen.count) = (at_end, count);
            // The row of a pressed point was not drawn: it left the view altogether. The next frame puts it back.
            if let Some(put) = seen.wanted.take().filter(|put| put.wanted.pressed) {
                seen.top = None;
                let at = ListOffset { item_ix: put.wanted.ix, offset_in_item: screen_px(0.0) };
                let (scroller, told) = (scroller.clone(), seen.told.clone());
                cx.defer(move |cx| {
                    scroller.update(cx, |s, cx| s.scroll_to_offset(at, cx));
                    told.iter().for_each(|told| told(AppMove::To, cx));
                });
                return;
            }
            // A press put back by a new width has no place yet and takes this one.
            let placed = seen.top.is_some();
            seen.press = seen.press.and_then(|press| {
                // Under a followed reply the top moves by itself: the point is kept for as long as it is in view.
                let kept = !placed
                    || match following && press.at_end {
                        true => seen.drawn_at(press).is_some_and(|y| y >= f32::from(bounds.top())),
                        false => near(press.top.into(), top.into()),
                    };
                kept.then_some(Press { top, ..press })
            });
            seen.top = Some(top);
        };
        canvas(tell, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
    }
}

/// After this layout, which holds the list: takes the list to the place its rows were drawn at, if row `ix` and those
/// after it were moved `up`. That is counted from where the list laid out: a row's own padding is in its offset.
fn put_at(seen: Rc<RefCell<Seen>>, scroller: Entity<MessageScrollerState>, moved: Option<(usize, f32)>, told: Told, cx: &mut App) {
    cx.defer(move |cx| {
        let laid = scroller.read(cx).logical_scroll_top();
        if let Some((ix, up)) = moved.filter(|(ix, _)| *ix == laid.item_ix) {
            let at = ListOffset { item_ix: ix, offset_in_item: laid.offset_in_item + screen_px(up) };
            scroller.update(cx, |s, cx| s.scroll_to_offset(at, cx));
            let state = scroller.read(cx);
            let (top, at_end) = (state.logical_scroll_top(), !state.is_scrolled_up());
            let mut seen = seen.borrow_mut();
            (seen.top, seen.at_end) = (Some(top), at_end);
            if let Some(press) = seen.press.as_mut() {
                press.top = top;
            }
        }
        told(AppMove::To, cx);
    });
}

#[cfg(test)]
#[path = "keep_place_front_tests.rs"]
mod tests;
