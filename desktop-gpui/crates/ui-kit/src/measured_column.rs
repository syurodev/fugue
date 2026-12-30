//! A long column of pieces of unknown height, of which only those near the screen are drawn (FUG-496).
//!
//! - The place is a piece and how far into it, so that heights learnt above never move what is read.
//! - Heights not yet known are measured a few each frame, within a budget, nearest first; then nothing more is asked for.
//! - The pieces a selection runs over stay drawn, so that nothing selected is lost.
//!
//! Owner: the Kit layer. Callers: `fugue-module-code`.

use std::cell::{Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{point, size, Bounds, Pixels, Point, SharedString, Size};
use gpui_component::scroll::ScrollbarHandle;

/// Measuring done in one frame beyond what is on screen.
pub const MEASURE_BUDGET: Duration = Duration::from_millis(4);
/// A slow piece shorter than this is one the Kit has not read yet.
const UNREAD: f32 = 48.0;
/// What a piece not yet measured is taken to be: so much a line, and so much around them.
const GUESSED_LINE: f32 = 21.0;
const GUESSED_PADDING: f32 = 28.0;

/// One piece: equal keys are equal content, so that a height is kept over a new read.
pub struct Item {
    pub key: SharedString,
    pub lines: u32,
    /// Read behind the screen (a long block, a diagram): short until it has been.
    pub slow: bool,
}

struct Held {
    item: Item,
    height: Option<Pixels>,
    /// Measured at another width or text size: kept until it is measured again.
    stale: bool,
    /// Pressed while on screen: it may become shorter at the same width, as a diagram shown as code does.
    free: bool,
}

#[derive(Default)]
struct Inner {
    items: Vec<Held>,
    top: usize,
    within: Pixels,
    /// A piece to go to and the part of its height to stand at; held until the piece is measured.
    aim: Option<(usize, f32)>,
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
        (self.top, self.within, self.aim) = (at, rest, None);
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
        let kept: HashMap<&SharedString, (Pixels, bool)> =
            old.iter().filter_map(|held| Some((&held.item.key, (held.height?, held.stale)))).collect();
        inner.items = items
            .into_iter()
            .map(|item| {
                let known = kept.get(&item.key);
                Held { height: known.map(|known| known.0), stale: known.is_some_and(|known| known.1), free: false, item }
            })
            .collect();
        inner.top = inner.top.min(inner.items.len().saturating_sub(1));
        (inner.press, inner.held, inner.dragging) = (None, None, false);
        inner.drawn.clear();
    }

    /// Goes to piece `at`, `part` of its height in.
    pub fn go_to(&self, at: usize, part: f32) {
        self.write().aim = Some((at, part.clamp(0.0, 1.0)));
    }

    /// The top piece and the part of it above the view; `None` while there is somewhere to go or nothing to show.
    pub fn place(&self) -> Option<(usize, f32)> {
        let inner = self.read();
        if inner.aim.is_some() || inner.items.is_empty() {
            return None;
        }
        let height = inner.height(inner.top);
        Some((inner.top, if height > Pixels::ZERO { inner.within / height } else { 0.0 }))
    }

    pub fn top(&self) -> (usize, Pixels) {
        let inner = self.read();
        (inner.top, inner.within)
    }

    pub fn scroll_by(&self, down: Pixels) {
        let mut inner = self.write();
        (inner.within, inner.aim) = (inner.within + down, None);
    }

    pub fn to_start(&self) {
        let mut inner = self.write();
        (inner.top, inner.within, inner.aim) = (0, Pixels::ZERO, None);
    }

    pub fn to_end(&self) {
        let mut inner = self.write();
        let last = inner.items.len().saturating_sub(1);
        // Past the end: the next layout brings it back to the last screen.
        (inner.top, inner.within, inner.aim) = (last, inner.height(last), None);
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

#[path = "measured_column_element.rs"]
mod element;
pub use element::{measured_column, MeasuredColumn};

#[cfg(test)]
#[path = "measured_column_tests.rs"]
mod tests;
