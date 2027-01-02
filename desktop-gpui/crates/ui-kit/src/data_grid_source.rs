//! What a module gives the data grid (FUG-453) and what the grid tells it back. Plain values, no GPUI view.

use std::borrow::Cow;
use std::ops::Range;

use gpui::{Pixels, Point, SharedString};

/// The rows of a grid. The module keeps them in an `Entity` of its own and calls `cx.notify()` on it after a change.
/// Only cells in view are asked for, each frame they are drawn: hand out borrowed text, do not build the page.
pub trait GridSource: 'static {
    /// Changes when the rows are replaced (another result), not when a page is appended. A new number puts the grid
    /// back at the start with nothing selected.
    fn generation(&self) -> u64 {
        0
    }
    fn rows(&self) -> usize;
    fn columns(&self) -> usize;
    fn column(&self, col: usize) -> ColumnHead<'_>;
    fn cell(&self, row: usize, col: usize) -> GridCell<'_>;
    fn status(&self) -> GridStatus {
        GridStatus::Ready
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColumnHead<'a> {
    pub name: &'a str,
    /// A second, quieter line under the name: a type.
    pub detail: Option<&'a str>,
    /// The mark of the column the rows are sorted by. The module sorts; the grid only draws the mark.
    pub sort: Option<SortOrder>,
    /// A column of numbers: its values and its header stand on the right, the sort mark on the left.
    pub numeric: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortOrder {
    Ascending,
    Descending,
}

/// How a cell reads. Each is told apart by more than its colour: a missing value and an empty one are words in a
/// bordered pill (the text "NULL" has none), a number stands on the right, an error has its icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellTone {
    #[default]
    Normal,
    Null,
    Empty,
    Number,
    Muted,
    Error,
}

#[derive(Clone, Debug)]
pub struct GridCell<'a> {
    /// Untrusted text. The grid writes out what would not be seen and draws it on one line.
    pub text: Cow<'a, str>,
    pub tone: CellTone,
    /// The source holds only a part of the value.
    pub cut: bool,
    /// Outgoing foreign-key cell whose value is present and uncut: draws a jump arrow.
    pub jump: bool,
}

impl<'a> GridCell<'a> {
    pub fn new(text: impl Into<Cow<'a, str>>, tone: CellTone) -> Self {
        Self { text: text.into(), tone, cut: false, jump: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GridStatus {
    #[default]
    Ready,
    /// The first page is on its way, or the rows on show are being loaded again: then a line in view says so.
    Loading,
    /// A further page is on its way; a line after the last row says so.
    LoadingMore,
    /// The load failed, with a message the module may show (no content of the user's data in it). Over rows on show
    /// the message stays in view. The retry control is the module's: see `DataGrid::retry_slot`.
    Failed(SharedString),
    /// A further page did not come: the message is a line after the last row.
    FailedMore(SharedString),
}

/// What a selection takes: a range of cells, whole rows, whole columns, or everything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionKind {
    Cells,
    Rows,
    Columns,
    All,
}

/// A selection as a module reads and sets it. Of `rect`, `Rows` means the rows, `Columns` the columns and `All`
/// nothing: they cover the whole of the other direction, and go on covering it as rows arrive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridSelection {
    pub kind: SelectionKind,
    pub rect: GridRect,
}

/// A rectangle of cells, by row and column positions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridRect {
    pub rows: Range<usize>,
    pub cols: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GridEvent {
    /// A double press on a cell, or Enter on it.
    Activate { row: usize, col: usize },
    /// Ctrl/Cmd+C: the selection. The module makes the text and writes it.
    Copy(GridRect),
    /// A right press on a cell, Shift+F10 or the Menu key; `at` is where the menu opens, in window coordinates.
    Menu { row: usize, col: usize, at: Point<Pixels> },
    /// The view came near the last row: the module appends the next page if it has one. Sent once for a number of
    /// rows, so a page that comes back empty ends the asking. It is sent again after a load failed or rows went.
    NearEnd,
    /// The sort mark of a column was pressed (or Enter while columns are selected).
    Sort { col: usize },
    /// The foreign-key jump arrow of a cell was pressed, or Ctrl/Cmd+Enter on that cell.
    Jump { row: usize, col: usize },
    /// The selected cells changed.
    Selected(Option<GridRect>),
}
