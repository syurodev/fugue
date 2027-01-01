//! What is selected in the data grid, and how presses and keys change it. Pure.

use crate::data_grid_source::{GridRect, GridSelection, SelectionKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pos {
    pub row: usize,
    pub col: usize,
}

/// From `anchor` to `focus`. The focus is where the keyboard stands; in `Rows` that is its row, in `Columns` its column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub mode: SelectionKind,
    pub anchor: Pos,
    pub focus: Pos,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Move {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    /// Home and End: the first and last column of the row.
    RowStart,
    RowEnd,
    /// Ctrl/Cmd with Up and Down.
    Top,
    Bottom,
    /// Ctrl/Cmd with Home and End.
    First,
    Last,
}

impl Selection {
    pub fn cell(pos: Pos) -> Self {
        Self { mode: SelectionKind::Cells, anchor: pos, focus: pos }
    }

    /// A press on a cell (`Cells`), a row number (`Rows`) or a column header (`Cols`). With `extend` (Shift) the
    /// range runs from the old anchor.
    pub fn press(prev: Option<Self>, mode: SelectionKind, pos: Pos, extend: bool) -> Self {
        match prev {
            Some(prev) if extend => Self { mode, anchor: prev.anchor, focus: pos },
            _ => Self { mode, anchor: pos, focus: pos },
        }
    }

    /// Everything. The keyboard stays where it was, or goes to `start` (the first cell in view).
    pub fn all(prev: Option<Self>, start: Pos) -> Self {
        let at = prev.map_or(start, |s| s.focus);
        Self { mode: SelectionKind::All, anchor: at, focus: at }
    }

    /// What a module asked for, in a grid of `rows` by `cols`: of its rectangle, whole rows take the rows, whole
    /// columns the columns, everything neither. `None` when that holds no cell.
    pub fn of(asked: &GridSelection, rows: usize, cols: usize) -> Option<Self> {
        let GridSelection { kind, rect } = asked;
        let span =
            |range: &std::ops::Range<usize>, n: usize| (!range.is_empty() && range.start < n).then(|| (range.start, range.end.min(n) - 1));
        if rows == 0 || cols == 0 {
            return None;
        }
        let whole = |n: usize| Some((0, n - 1));
        let down = match kind {
            SelectionKind::Cells | SelectionKind::Rows => span(&rect.rows, rows),
            SelectionKind::Columns | SelectionKind::All => whole(rows),
        }?;
        let across = match kind {
            SelectionKind::Cells | SelectionKind::Columns => span(&rect.cols, cols),
            SelectionKind::Rows | SelectionKind::All => whole(cols),
        }?;
        // The keyboard stands at the far end of what was named, and at the start of what was not.
        let far = |named: bool, (first, last): (usize, usize)| if named { last } else { first };
        let row = far(matches!(kind, SelectionKind::Cells | SelectionKind::Rows), down);
        let col = far(matches!(kind, SelectionKind::Cells | SelectionKind::Columns), across);
        Some(Self { mode: *kind, anchor: Pos { row: down.0, col: across.0 }, focus: Pos { row, col } })
    }

    /// The cells covered in a grid of `rows` by `cols`; none when it has no cell.
    pub fn rect(&self, rows: usize, cols: usize) -> Option<GridRect> {
        if rows == 0 || cols == 0 {
            return None;
        }
        let span = |a: usize, b: usize, n: usize| a.min(b).min(n - 1)..a.max(b).min(n - 1) + 1;
        let across = || span(self.anchor.col, self.focus.col, cols);
        let down = || span(self.anchor.row, self.focus.row, rows);
        Some(match self.mode {
            SelectionKind::Cells => GridRect { rows: down(), cols: across() },
            SelectionKind::Rows => GridRect { rows: down(), cols: 0..cols },
            SelectionKind::Columns => GridRect { rows: 0..rows, cols: across() },
            SelectionKind::All => GridRect { rows: 0..rows, cols: 0..cols },
        })
    }

    /// The selection kept inside a grid that has become smaller.
    pub fn clamped(mut self, rows: usize, cols: usize) -> Option<Self> {
        if rows == 0 || cols == 0 {
            return None;
        }
        for pos in [&mut self.anchor, &mut self.focus] {
            pos.row = pos.row.min(rows - 1);
            pos.col = pos.col.min(cols - 1);
        }
        Some(self)
    }

    /// The selection after a movement key. With no selection yet, the key takes `start` (the first cell in view) and
    /// moves nowhere. `extend` (Shift) keeps the anchor; a selection of rows then only grows down or up, one of
    /// columns only sideways.
    pub fn moved(prev: Option<Self>, by: Move, extend: bool, start: Pos, rows: usize, cols: usize, page: usize) -> Option<Self> {
        if rows == 0 || cols == 0 {
            return None;
        }
        let (last_row, last_col, page) = (rows - 1, cols - 1, page.max(1));
        let Some(prev) = prev.and_then(|s| s.clamped(rows, cols)) else {
            return Some(Self::cell(Pos { row: start.row.min(last_row), col: start.col.min(last_col) }));
        };
        let mut to = prev.focus;
        match by {
            Move::Up => to.row = to.row.saturating_sub(1),
            Move::Down => to.row = (to.row + 1).min(last_row),
            Move::Left => to.col = to.col.saturating_sub(1),
            Move::Right => to.col = (to.col + 1).min(last_col),
            Move::PageUp => to.row = to.row.saturating_sub(page),
            Move::PageDown => to.row = (to.row + page).min(last_row),
            Move::RowStart => to.col = 0,
            Move::RowEnd => to.col = last_col,
            Move::Top => to.row = 0,
            Move::Bottom => to.row = last_row,
            Move::First => to = Pos { row: 0, col: 0 },
            Move::Last => to = Pos { row: last_row, col: last_col },
        }
        if !extend {
            return Some(Self::cell(to));
        }
        match prev.mode {
            SelectionKind::Rows => to.col = prev.focus.col,
            SelectionKind::Columns => to.row = prev.focus.row,
            SelectionKind::Cells => {}
            SelectionKind::All => return Some(Self { mode: SelectionKind::Cells, anchor: prev.focus, focus: to }),
        }
        Some(Self { focus: to, ..prev })
    }
}

#[cfg(test)]
#[path = "data_grid_select_tests.rs"]
mod tests;
