//! What the grid keeps between frames (FUG-453): column widths, the selection, and whether the next page was asked for.
//! Pure: the view reads the source and hands over its shape.

use crate::data_grid_layout::{clamp_width, offsets};
use crate::data_grid_select::Selection;
use crate::data_grid_source::GridRect;

/// How many rows before the last one the next page is asked for.
pub(crate) const NEAR_END: usize = 50;

#[derive(Default)]
pub(crate) struct GridModel {
    generation: u64,
    rows: usize,
    /// The names of the columns, to know the same result shape again.
    names: Vec<String>,
    widths: Vec<f32>,
    /// The columns whose width the user set.
    set_by_user: Vec<bool>,
    offsets: Vec<f32>,
    /// The widths were measured with rows there.
    sampled: bool,
    selection: Option<Selection>,
    /// The number of rows the next page was last asked at.
    asked_at: Option<usize>,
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

    /// Returns whether the selected cells changed.
    pub fn select(&mut self, selection: Option<Selection>) -> bool {
        let before = self.rect();
        self.selection = selection.and_then(|s| s.clamped(self.rows, self.cols()));
        self.rect() != before
    }

    /// Takes the source as it is now. `names` are its column names; `width_of` measures a column from its header and
    /// first rows, in design pixels.
    pub fn sync(&mut self, generation: u64, rows: usize, names: Vec<String>, mut width_of: impl FnMut(usize) -> f32) -> Synced {
        let before = self.rect();
        let replaced = generation != self.generation || names != self.names;
        let same_columns = names == self.names;
        if replaced {
            self.generation = generation;
            self.selection = None;
            self.asked_at = None;
            self.sampled = false;
        }
        if !same_columns {
            self.widths = vec![0.0; names.len()];
            self.set_by_user = vec![false; names.len()];
            self.names = names;
        }
        self.rows = rows;
        // Measured once for the header alone, and once more when the first rows are there.
        if !self.sampled && (replaced || rows > 0) {
            for (col, width) in self.widths.iter_mut().enumerate() {
                if !self.set_by_user[col] {
                    *width = clamp_width(width_of(col));
                }
            }
            self.sampled = rows > 0;
            self.offsets = offsets(&self.widths);
        }
        if self.offsets.is_empty() {
            self.offsets = offsets(&self.widths);
        }
        self.selection = self.selection.and_then(|s| s.clamped(rows, self.widths.len()));
        Synced { replaced, reselected: self.rect() != before }
    }

    pub fn set_width(&mut self, col: usize, width: f32) {
        let Some(at) = self.widths.get_mut(col) else { return };
        *at = clamp_width(width);
        self.set_by_user[col] = true;
        self.offsets = offsets(&self.widths);
    }

    /// Whether the next page is asked for now, with the rows up to `visible_end` in view. True once for a number of
    /// rows.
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
