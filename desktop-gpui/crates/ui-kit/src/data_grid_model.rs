//! What the grid keeps between frames (FUG-453): column widths, the selection, and whether the next page was asked for.
//! Pure: the view reads the source and hands over its shape.

use std::ops::Range;

use crate::data_grid_layout::{clamp_width, offsets, COL_AUTO, SAMPLE_ROWS};
use crate::data_grid_select::Selection;
use crate::data_grid_source::{GridRect, GridSelection};

/// How many rows before the last one the next page is asked for.
pub(crate) const NEAR_END: usize = 50;

#[derive(Default)]
pub(crate) struct GridModel {
    generation: u64,
    rows: usize,
    /// The names of the columns, to know the same result shape again.
    names: Vec<String>,
    /// The columns whose values stand on the right.
    numeric: Vec<bool>,
    widths: Vec<f32>,
    /// The columns whose width the user set.
    set_by_user: Vec<bool>,
    offsets: Vec<f32>,
    /// How many of the first rows the widths have seen, up to `SAMPLE_ROWS`.
    seen: usize,
    selection: Option<Selection>,
    /// The number of rows the next page was last asked at.
    asked_at: Option<usize>,
}

/// The source as a sync finds it.
pub(crate) struct Shape {
    pub generation: u64,
    pub rows: usize,
    pub names: Vec<String>,
    pub numeric: Vec<bool>,
    /// The last load failed.
    pub failed: bool,
    /// The pointer is held on the grid: no column moves under it.
    pub held: bool,
}

/// What a sync did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Synced {
    /// The rows were replaced: the view goes back to the start.
    pub replaced: bool,
    /// The selected cells are others than before.
    pub reselected: bool,
}

impl GridModel {
    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cols(&self) -> usize {
        self.widths.len()
    }

    pub fn numeric(&self) -> &[bool] {
        &self.numeric
    }

    pub fn widths(&self) -> &[f32] {
        &self.widths
    }

    /// Design pixels: `offsets()[i]..offsets()[i + 1]` is column `i`.
    pub fn offsets(&self) -> &[f32] {
        &self.offsets
    }

    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    pub fn rect(&self) -> Option<GridRect> {
        self.selection.and_then(|s| s.rect(self.rows, self.cols()))
    }

    /// Takes a module's selection. What is selected already stays as it is, keyboard and all. Returns whether the
    /// selected cells changed.
    pub fn apply(&mut self, asked: Option<&GridSelection>) -> bool {
        let (rows, cols) = (self.rows, self.cols());
        let to = asked.and_then(|asked| Selection::of(asked, rows, cols));
        let same = |now: Selection, new: Selection| now.mode == new.mode && now.rect(rows, cols) == new.rect(rows, cols);
        if matches!((self.selection, to), (Some(now), Some(new)) if same(now, new)) {
            return false;
        }
        self.select(to)
    }

    /// Returns whether the selected cells changed.
    pub fn select(&mut self, selection: Option<Selection>) -> bool {
        let before = self.rect();
        self.selection = selection.and_then(|s| s.clamped(self.rows, self.cols()));
        self.rect() != before
    }

    /// Whether rows have arrived that the widths have not seen.
    pub fn unsampled(&self) -> bool {
        self.seen < self.rows.min(SAMPLE_ROWS)
    }

    /// Takes the source as it is now. `width_of` measures a column from its header and the given rows, in design
    /// pixels.
    pub fn sync(&mut self, shape: Shape, mut width_of: impl FnMut(usize, Range<usize>) -> f32) -> Synced {
        let before = self.rect();
        let same_columns = shape.names == self.names;
        let replaced = shape.generation != self.generation || !same_columns;
        if replaced {
            self.generation = shape.generation;
            self.selection = None;
            self.asked_at = None;
            self.seen = 0;
        }
        if !same_columns {
            self.widths = vec![0.0; shape.names.len()];
            self.set_by_user = vec![false; shape.names.len()];
            self.names = shape.names;
        }
        // A failed load and rows that went are both worth asking for again.
        if shape.failed || shape.rows < self.rows {
            self.asked_at = None;
        }
        self.numeric = shape.numeric;
        self.rows = shape.rows;
        let sample = self.rows.min(SAMPLE_ROWS);
        // Rows that went may be followed by others in their place, which no width has seen.
        self.seen = self.seen.min(sample);
        if replaced || (sample > self.seen && !shape.held) {
            let from = if replaced { 0 } else { self.seen };
            for (col, width) in self.widths.iter_mut().enumerate() {
                if !self.set_by_user[col] {
                    let measured = clamp_width(width_of(col, from..sample)).min(COL_AUTO);
                    // The first measure sets; later rows only make a column wider.
                    *width = if replaced { measured } else { width.max(measured) };
                }
            }
            self.seen = sample;
            self.offsets = offsets(&self.widths);
        }
        if self.offsets.is_empty() {
            self.offsets = offsets(&self.widths);
        }
        self.selection = self.selection.and_then(|s| s.clamped(self.rows, self.widths.len()));
        Synced { replaced, reselected: self.rect() != before }
    }

    pub fn set_width(&mut self, col: usize, width: f32) {
        let Some(at) = self.widths.get_mut(col) else { return };
        *at = clamp_width(width);
        self.set_by_user[col] = true;
        self.offsets = offsets(&self.widths);
    }

    /// Whether the next page is asked for now, with the rows up to `visible_end` in view. True once for a number of
    /// rows: a page that comes back empty ends the asking.
    pub fn near_end(&mut self, visible_end: usize) -> bool {
        if self.rows == 0 || visible_end + NEAR_END < self.rows || self.asked_at == Some(self.rows) {
            return false;
        }
        self.asked_at = Some(self.rows);
        true
    }
}

#[cfg(test)]
#[path = "data_grid_model_tests.rs"]
mod tests;
