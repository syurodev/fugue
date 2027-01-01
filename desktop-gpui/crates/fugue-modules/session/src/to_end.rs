//! A way down a transcript, slid: back to its end, or on to a message that was just sent. A step of the list's place is
//! taken on every frame, gathering speed and braking once the row it goes to is drawn (`ui_kit::WayBack`). A reader who
//! scrolls on the way keeps their place. The list gives no row heights and no distance, so the rows tell where they are
//! as they are drawn. Owner: the transcript view.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, App, Entity, ListOffset};
use gpui_component::message_scroller::MessageScrollerState;
use ui_kit::{screen_px, WayBack};

/// The longest time one step counts, in seconds: after a hitch the view does not leap.
const LONGEST_STEP: f32 = 0.05;

/// A row as it was last drawn, in the window.
#[derive(Clone, Copy)]
struct Row {
    ix: usize,
    top: f32,
    height: f32,
}

#[derive(Default)]
pub(crate) struct ToEnd {
    rows: Rc<RefCell<Vec<Row>>>,
    /// The top and the bottom of the list's place in the window.
    view: Rc<Cell<(f32, f32)>>,
    run: Option<Run>,
}

struct Run {
    way: WayBack,
    at: Instant,
    /// Where the view was put by the last step: the key of the row at its top, if that is a row, and the place.
    put: Option<(Option<String>, ListOffset)>,
}

/// Where a way goes.
#[derive(Clone, Copy)]
pub(crate) enum Goal {
    /// The end. `under` is the room the list keeps below its last row.
    End { under: f32 },
    /// The row at `ix`, `above` pixels under the top of the view.
    Row { ix: usize, above: f32 },
}

/// What a step came to.
pub(crate) enum Step {
    Going,
    /// The view is where the way goes.
    There,
    /// The reader moved the view.
    Left,
}

impl ToEnd {
    pub(crate) fn start(&mut self, now: Instant) {
        self.run = Some(Run { way: WayBack::default(), at: now, put: None });
    }

    pub(crate) fn going(&self) -> bool {
        self.run.is_some()
    }

    /// Ends the way where it is and forgets what the last frame drew, which no step will read. Says whether it was on.
    pub(crate) fn stop(&mut self) -> bool {
        self.rows.borrow_mut().clear();
        self.run.take().is_some()
    }

    /// `row`, the row at `ix`, telling where it is drawn.
    pub(crate) fn row(rows: &Seen, ix: usize, row: AnyElement) -> AnyElement {
        let rows = rows.0.clone();
        let told = canvas(
            move |bounds, _, _| {
                let at = Row { ix, top: f32::from(bounds.top()), height: f32::from(bounds.size.height) };
                rows.borrow_mut().push(at);
            },
            |_, _, _, _| {},
        );
        div().relative().w_full().child(row).child(told.absolute().top_0().left_0().size_full()).into_any_element()
    }

    pub(crate) fn seen(&self) -> Seen {
        Seen(self.rows.clone())
    }

    /// Drawn over the list: it takes the list's place.
    pub(crate) fn frame(&self) -> impl IntoElement {
        let view = self.view.clone();
        canvas(move |bounds, _, _| view.set((f32::from(bounds.top()), f32::from(bounds.bottom()))), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }

    /// One step, from what the last frame drew. `key_at` names the row at an index, so that the row at the top is still
    /// known when rows come and go around it.
    pub(crate) fn step(
        &mut self,
        scroller: &Entity<MessageScrollerState>,
        goal: Goal,
        key_at: impl Fn(usize, &App) -> Option<String>,
        now: Instant,
        cx: &mut App,
    ) -> Option<Step> {
        let drawn = std::mem::take(&mut *self.rows.borrow_mut());
        let run = self.run.as_mut()?;
        let (mut top, count, following) = scroller.read_with(cx, |s, _| (s.logical_scroll_top(), s.item_count(), s.is_following_tail()));
        if drawn.is_empty() {
            return Some(Step::Going);
        }
        let (view_top, view_bottom) = self.view.get();
        let (left, end) = way_left(&drawn, goal, count, (view_top, view_bottom));
        // Before the arrival: what was drawn is from before a scroll that came after it. A list that follows its end was
        // not taken anywhere else.
        if let Some((key, put)) = run.put.as_ref().filter(|_| !following) {
            let row = match (key, key_at(top.item_ix, cx)) {
                (Some(was), Some(is)) => *was == is,
                _ => top.item_ix == put.item_ix,
            };
            if !row || (top.offset_in_item - put.offset_in_item).abs() >= screen_px(1.0) {
                self.run = None;
                return Some(Step::Left);
            }
        }
        if left.is_some_and(|left| left <= 0.5) {
            self.run = None;
            return Some(Step::There);
        }
        let time = now.saturating_duration_since(run.at).as_secs_f32().min(LONGEST_STEP);
        run.at = now;
        let view = view_bottom - view_top;
        if left.is_none() && run.way.give_up(time) {
            top = near_end(&drawn, view, top, end);
        } else {
            top = down(&drawn, top, count, run.way.step(left, view, time));
        }
        scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(top, cx));
        run.put = Some((key_at(top.item_ix, cx), top));
        Some(Step::Going)
    }
}

/// How far is left to go, if the rows that were drawn tell it, and the row the way ends before.
fn way_left(drawn: &[Row], goal: Goal, count: usize, (view_top, view_bottom): (f32, f32)) -> (Option<f32>, usize) {
    let row = |ix| drawn.iter().find(|row| row.ix == ix);
    match goal {
        Goal::End { under } => (row(count.saturating_sub(1)).map(|row| row.top + row.height + under - view_bottom), count),
        Goal::Row { ix, above } => {
            // A row starts where the one before it ends, which a long one tells from far off.
            let before = || ix.checked_sub(1).and_then(row).map(|row| row.top + row.height);
            (row(ix).map(|row| row.top).or_else(before).map(|top| top - above - view_top), ix + 1)
        }
    }
}

/// `go` pixels further down than `top`, over the rows that were drawn.
fn down(drawn: &[Row], mut top: ListOffset, count: usize, go: f32) -> ListOffset {
    let mut into = f32::from(top.offset_in_item) + go;
    while let Some(row) = drawn.iter().find(|row| row.ix == top.item_ix).filter(|_| top.item_ix + 1 < count) {
        if into < row.height {
            break;
        }
        into -= row.height;
        top.item_ix += 1;
    }
    top.offset_in_item = screen_px(into);
    top
}

/// A row about two views above the row before `end`, going by the rows drawn now, and always further down than `top`.
fn near_end(drawn: &[Row], view: f32, top: ListOffset, end: usize) -> ListOffset {
    let height = drawn.iter().map(|row| row.height).sum::<f32>() / drawn.len().max(1) as f32;
    let rows = ((view / height.max(1.0)).ceil() as usize * 2).max(2);
    let item_ix = end.saturating_sub(rows + 1).max(top.item_ix + 1).min(end.saturating_sub(1));
    ListOffset { item_ix, offset_in_item: screen_px(0.0) }
}

/// Where the rows of a list tell their places.
#[derive(Clone)]
pub(crate) struct Seen(Rc<RefCell<Vec<Row>>>);

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: (f32, f32) = (0.0, 600.0);
    const MESSAGE: Goal = Goal::Row { ix: 5, above: 64.0 };

    #[test]
    fn a_message_that_is_not_drawn_is_as_far_as_the_row_before_it_ends() {
        // A reply far taller than the view: the message under it is not drawn until the view is nearly there.
        let drawn = [Row { ix: 4, top: -900.0, height: 20_000.0 }];
        assert_eq!(way_left(&drawn, MESSAGE, 6, VIEW), (Some(19_036.0), 6));
    }

    #[test]
    fn a_drawn_message_says_itself_how_far_it_is() {
        let drawn = [Row { ix: 4, top: -900.0, height: 1_000.0 }, Row { ix: 5, top: 120.0, height: 40.0 }];
        assert_eq!(way_left(&drawn, MESSAGE, 6, VIEW), (Some(56.0), 6));
    }

    #[test]
    fn nothing_is_known_of_a_message_whose_neighbours_are_not_drawn() {
        let drawn = [Row { ix: 2, top: 0.0, height: 100.0 }];
        assert_eq!(way_left(&drawn, MESSAGE, 6, VIEW), (None, 6));
    }

    /// One step over a list whose first row is far taller than the view, with `above` rows put in before the others.
    fn stepped(
        to_end: &mut ToEnd,
        scroller: &Entity<MessageScrollerState>,
        above: usize,
        now: Instant,
        cx: &mut gpui::TestAppContext,
    ) -> Option<Step> {
        to_end.rows.borrow_mut().push(Row { ix: above, top: 0.0, height: 2_000.0 });
        let key_at = move |ix: usize, _: &App| Some(ix.checked_sub(above).map_or_else(|| format!("new{ix}"), |was| format!("r{was}")));
        cx.update(|cx| to_end.step(scroller, Goal::End { under: 0.0 }, key_at, now, cx))
    }

    /// A slide of ten rows that has taken its first step.
    fn on_the_way(cx: &mut gpui::TestAppContext) -> (ToEnd, Entity<MessageScrollerState>, ListOffset, Instant) {
        let scroller = cx.new(|cx| MessageScrollerState::new(10, cx));
        // At the start, so that a row that arrives does not take the list to its end by itself.
        let start = ListOffset { item_ix: 0, offset_in_item: screen_px(0.0) };
        scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(start, cx));
        let (mut to_end, now) = (ToEnd::default(), Instant::now());
        to_end.view.set(VIEW);
        to_end.start(now);
        let next = now + std::time::Duration::from_millis(16);
        assert!(matches!(stepped(&mut to_end, &scroller, 0, next, cx), Some(Step::Going)));
        let put = scroller.read_with(cx, |s, _| s.logical_scroll_top());
        (to_end, scroller, put, next + std::time::Duration::from_millis(16))
    }

    #[gpui::test]
    fn rows_that_come_in_above_do_not_end_the_way(cx: &mut gpui::TestAppContext) {
        let (mut to_end, scroller, _, next) = on_the_way(cx);
        scroller.update(cx, |scroller, cx| scroller.splice(0..0, 3, cx));
        assert!(matches!(stepped(&mut to_end, &scroller, 3, next, cx), Some(Step::Going)));
    }

    #[gpui::test]
    fn a_reader_one_row_down_as_a_row_arrives_is_left_where_they_are(cx: &mut gpui::TestAppContext) {
        let (mut to_end, scroller, put, next) = on_the_way(cx);
        scroller.update(cx, |scroller, cx| {
            scroller.append(1, cx);
            scroller.scroll_to_offset(ListOffset { item_ix: put.item_ix + 1, ..put }, cx);
        });
        assert!(matches!(stepped(&mut to_end, &scroller, 0, next, cx), Some(Step::Left)));
    }
}
