//! A long column of pieces of unknown height, of which only those near the screen are drawn (FUG-496).
//!
//! - The place is a piece and how far into it, so that heights learnt above never move what is read.
//! - Heights not yet known are measured a few each frame, within a budget, nearest first; then nothing more is asked for.
//! - A piece is not read while something in it says so (`mark_unread`): until then no height of it is kept, no aim is
//!   spent on it and no place in it is told.
//! - The pieces a selection runs over stay drawn, so that nothing selected is lost.
//!
//! Owner: the Kit layer. Callers: `fugue-module-code`.

use std::cell::{Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{point, size, App, Bounds, Pixels, Point, SharedString, Size};
use gpui_component::scroll::ScrollbarHandle;

/// Measuring done in one frame beyond what is on screen.
pub const MEASURE_BUDGET: Duration = Duration::from_millis(4);
/// What a piece not yet measured is taken to be: so much a line, and so much around them.
const GUESSED_LINE: f32 = 21.0;
const GUESSED_PADDING: f32 = 28.0;

/// One piece: equal keys are equal content, so that a height is kept over a new read.
pub struct Item {
    pub key: SharedString,
    pub lines: u32,
}

/// Set while a piece is laid out, by what in it is not read yet.
#[derive(Default)]
struct Unread(bool);

impl gpui::Global for Unread {}

/// Says that the piece being laid out is not at its height yet. What says so draws again once it is.
pub fn mark_unread(cx: &mut App) {
    cx.default_global::<Unread>().0 = true;
}

/// What is known of the height of a piece: the height, whether it is stale, and its body.
type Known = (Pixels, bool, Option<(Pixels, Pixels)>);

struct Held {
    item: Item,
    height: Option<Pixels>,
    /// Where its body starts in it and how high that is, when it said so (`column_body`).
    body: Option<(Pixels, Pixels)>,
    /// Measured at another width or text size: kept until it is measured again.
    stale: bool,
    /// Said so when it was last laid out.
    unread: bool,
}

#[derive(Default)]
struct Inner {
    items: Vec<Held>,
    top: usize,
    within: Pixels,
    /// A piece to go to and the part of its height to stand at; held until the piece is measured.
    aim: Option<(usize, f32)>,
    /// How many times `go_to` was asked; where the last one came to stand, `None` once scrolled from there.
    jumps: u64,
    landing: bool,
    landed: Option<(usize, Pixels)>,
    /// Where a selection was pressed, the pieces it has run over, and whether the button is still down.
    press: Option<usize>,
    held: Option<(usize, usize)>,
    dragging: bool,
    width: Pixels,
    rem: Pixels,
    view: Bounds<Pixels>,
    budget: Duration,
    /// Where each piece laid out in the last frame starts, for the pointer.
    drawn: Vec<(usize, Pixels, Pixels)>,
}

impl Inner {
    fn height(&self, at: usize) -> Pixels {
        let Some(held) = self.items.get(at) else { return Pixels::ZERO };
        let guess = || (GUESSED_PADDING + GUESSED_LINE * held.item.lines as f32) * f32::from(self.rem.max(crate::screen_px(16.0))) / 16.0;
        held.height.unwrap_or_else(|| crate::screen_px(guess()))
    }

    /// The offset of the body of piece `at` in it, and its height: all of the piece when it named none.
    fn body(&self, at: usize) -> (Pixels, Pixels) {
        let held = self.items.get(at).and_then(|held| held.body);
        held.unwrap_or_else(|| (Pixels::ZERO, self.height(at)))
    }

    fn above(&self, at: usize) -> Pixels {
        (0..at).fold(Pixels::ZERO, |sum, at| sum + self.height(at))
    }

    fn total(&self) -> Pixels {
        self.above(self.items.len())
    }

    /// The top piece and offset that stand `y` below the start of the column.
    fn stand_at(&mut self, y: Pixels) {
        let mut rest = y.max(Pixels::ZERO);
        let mut at = 0;
        while at + 1 < self.items.len() && rest >= self.height(at) {
            rest -= self.height(at);
            at += 1;
        }
        (self.top, self.within, self.aim, self.landing, self.landed) = (at, rest, None, false, None);
    }

    fn pending(&self) -> usize {
        self.items.iter().filter(|held| held.height.is_none() || held.stale).count()
    }

    fn hold_to(&mut self, at: usize) {
        let (from, to) = self.held.unwrap_or((at, at));
        self.held = Some((from.min(at), to.max(at)));
    }

    /// The piece under `y`, or the nearest one drawn.
    fn piece_under(&self, y: Pixels) -> Option<usize> {
        let near = |top: Pixels, height: Pixels| (top - y).max(y - (top + height)).max(Pixels::ZERO);
        let nearest = self.drawn.iter().min_by(|a, b| near(a.1, a.2).partial_cmp(&near(b.1, b.2)).unwrap_or(std::cmp::Ordering::Equal));
        nearest.map(|piece| piece.0)
    }
}

/// The place and heights of a column, kept by its owner from frame to frame.
#[derive(Clone)]
pub struct ColumnState(Rc<RefCell<Inner>>);

impl ColumnState {
    /// `budget` is [`MEASURE_BUDGET`]; a test gives none, so that a frame measures one piece.
    pub fn new(budget: Duration) -> Self {
        Self(Rc::new(RefCell::new(Inner { budget, ..Inner::default() })))
    }

    fn read(&self) -> Ref<'_, Inner> {
        self.0.borrow()
    }

    fn write(&self) -> RefMut<'_, Inner> {
        self.0.borrow_mut()
    }

    /// Takes new pieces. One with the content of an old one keeps its height; the place stays on its piece number.
    pub fn set_items(&self, items: Vec<Item>) {
        let mut inner = self.write();
        let old = std::mem::take(&mut inner.items);
        // The text being read may have changed while what is above it has not: it stands at its old height until laid, and
        // the offset in it stands too, unlike after a change of width.
        let top = old.get(inner.top).and_then(|held| held.height);
        let top_key = old.get(inner.top).map(|held| held.item.key.clone());
        let kept: HashMap<&SharedString, Known> =
            old.iter().filter_map(|held| Some((&held.item.key, (held.height?, held.stale, held.body)))).collect();
        let at_top = inner.top;
        inner.items = items
            .into_iter()
            .enumerate()
            .map(|(at, item)| {
                // Another text at the top keeps the old height even when a piece elsewhere had the same one: a shorter
                // height taken before layout would throw the offset over several pieces.
                let held = top.filter(|_| at == at_top).map(|height| (height, false, None));
                let same = kept.get(&item.key).copied();
                let known = match at == at_top && top_key.as_ref() != Some(&item.key) {
                    true => held.or(same),
                    false => same.or(held),
                };
                let (height, body) = (known.map(|known| known.0), known.and_then(|known| known.2));
                Held { height, body, stale: known.is_some_and(|known| known.1), unread: false, item }
            })
            .collect();
        inner.top = inner.top.min(inner.items.len().saturating_sub(1));
        (inner.press, inner.held, inner.dragging) = (None, None, false);
        inner.drawn.clear();
    }

    /// Goes to piece `at`, `part` of its height in.
    pub fn go_to(&self, at: usize, part: f32) {
        let mut inner = self.write();
        // The part of a piece of no lines is no number: on arm64 it would stay one in the offset.
        let part = if part.is_nan() { 0.0 } else { part.clamp(0.0, 1.0) };
        (inner.aim, inner.landing, inner.landed) = (Some((at, part)), true, None);
        inner.jumps += 1;
    }

    /// How many times `go_to` was asked.
    pub fn jumps(&self) -> u64 {
        self.read().jumps
    }

    /// Whether the column still stands where `go_to` number `jump` took it, or is on its way: no other
    /// since, and nothing has scrolled it.
    pub fn stayed(&self, jump: u64) -> bool {
        let inner = self.read();
        jump == inner.jumps && (inner.landing || inner.landed == Some((inner.top, inner.within)))
    }

    /// The top piece and the part of it above the view; `None` while there is somewhere to go or nothing to show.
    pub fn place(&self) -> Option<(usize, f32)> {
        let inner = self.read();
        if inner.aim.is_some() || inner.items.get(inner.top).is_none_or(|held| held.unread) {
            return None;
        }
        let (above, body) = inner.body(inner.top);
        let part = if body > Pixels::ZERO { ((inner.within - above) / body).clamp(0.0, 1.0) } else { 0.0 };
        Some((inner.top, part))
    }

    pub fn top(&self) -> (usize, Pixels) {
        let inner = self.read();
        (inner.top, inner.within)
    }

    pub fn scroll_by(&self, down: Pixels) {
        let mut inner = self.write();
        (inner.within, inner.aim, inner.landing, inner.landed) = (inner.within + down, None, false, None);
    }

    pub fn to_start(&self) {
        let mut inner = self.write();
        (inner.top, inner.within, inner.aim, inner.landing, inner.landed) = (0, Pixels::ZERO, None, false, None);
    }

    pub fn to_end(&self) {
        let mut inner = self.write();
        let last = inner.items.len().saturating_sub(1);
        // Past the end: the next layout brings it back to the last screen.
        (inner.top, inner.within, inner.aim, inner.landing, inner.landed) = (last, inner.height(last), None, false, None);
    }

    /// Pieces whose height is still to be measured.
    pub fn pending(&self) -> usize {
        self.read().pending()
    }

    /// The pieces laid out in the last frame, with where each starts on screen and how tall it is.
    pub fn drawn(&self) -> Vec<(usize, Pixels, Pixels)> {
        let mut drawn = self.read().drawn.clone();
        drawn.sort_unstable_by_key(|piece| piece.0);
        drawn
    }

    pub fn view_height(&self) -> Pixels {
        self.read().view.size.height
    }
}

impl ScrollbarHandle for ColumnState {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.read().view
    }

    fn offset(&self) -> Point<Pixels> {
        let inner = self.read();
        point(Pixels::ZERO, -(inner.above(inner.top) + inner.within))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut inner = self.write();
        let lowest = (inner.total() - inner.view.size.height).max(Pixels::ZERO);
        inner.stand_at((-offset.y).min(lowest));
    }

    fn content_size(&self) -> Size<Pixels> {
        let inner = self.read();
        size(inner.view.size.width, inner.total().max(inner.view.size.height))
    }
}

#[path = "measured_column_body.rs"]
mod body;
#[path = "measured_column_element.rs"]
mod element;
pub use body::column_body;
pub use element::{measured_column, MeasuredColumn};

#[cfg(test)]
#[path = "measured_column_tests.rs"]
mod tests;
