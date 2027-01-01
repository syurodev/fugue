//! The measures of the data grid (FUG-453): column widths, what is in view, where a point falls. Pure; lengths are
//! screen pixels unless a name says design pixels.

use std::ops::Range;

/// The narrowest and widest a column is, in design pixels.
pub(crate) const COL_MIN: f32 = 64.0;
pub(crate) const COL_MAX: f32 = 640.0;
/// The widest a column is made on its own: one long value does not take the window. A drag or a fit goes to `COL_MAX`.
pub(crate) const COL_AUTO: f32 = 360.0;
/// The rows whose values the first widths are measured from.
pub(crate) const SAMPLE_ROWS: usize = 50;
/// How close to a column's right edge a press takes the edge.
pub(crate) const EDGE_GRAB: f32 = 4.0;
/// The room at the right of a header cell that the sort mark takes.
pub(crate) const SORT_W: f32 = 24.0;
/// The most a drag past the edge scrolls in one step.
const AUTO_MAX: f32 = 80.0;

pub(crate) fn clamp_width(w: f32) -> f32 {
    w.ceil().clamp(COL_MIN, COL_MAX)
}

/// Left edge of each column and the end of the last: `offsets[i]..offsets[i + 1]` is column `i`.
pub(crate) fn offsets(widths: &[f32]) -> Vec<f32> {
    let mut at = 0.0;
    let mut out = Vec::with_capacity(widths.len() + 1);
    out.push(at);
    for w in widths {
        at += w;
        out.push(at);
    }
    out
}

/// The rows any part of which is between `scroll` and `scroll + view`.
pub(crate) fn visible_rows(scroll: f64, view: f32, row_h: f32, rows: usize) -> Range<usize> {
    if row_h <= 0.0 || view <= 0.0 {
        return 0..0;
    }
    let row_h = f64::from(row_h);
    let first = ((scroll / row_h).floor().max(0.0) as usize).min(rows);
    let end = (((scroll + f64::from(view)) / row_h).ceil().max(0.0) as usize).min(rows);
    first..end.max(first)
}

/// The columns any part of which is in view. `offsets` are design pixels, `scale` turns them into screen pixels.
pub(crate) fn visible_cols(offsets: &[f32], scale: f32, scroll: f32, view: f32) -> Range<usize> {
    let cols = offsets.len().saturating_sub(1);
    if cols == 0 || view <= 0.0 {
        return 0..0;
    }
    let first = offsets[1..].partition_point(|&end| end * scale <= scroll);
    let end = offsets[..cols].partition_point(|&start| start * scale < scroll + view);
    first..end.max(first)
}

/// The scroll that shows `start..start + len`, moving as little as it can; the start wins when it does not fit.
pub(crate) fn reveal(scroll: f64, view: f64, start: f64, len: f64) -> f64 {
    if start < scroll {
        start
    } else if start + len > scroll + view {
        (start + len - view).min(start)
    } else {
        scroll
    }
}

/// How far one step of a drag scrolls, for a pointer `past` pixels beyond the edge (negative before the start).
pub(crate) fn auto_step(past: f32) -> f32 {
    if past == 0.0 {
        0.0
    } else {
        past.signum() * (past.abs() * 0.5).clamp(4.0, AUTO_MAX)
    }
}

/// Where the parts of a grid of `width` by `height` stand.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Geometry {
    pub width: f32,
    pub height: f32,
    pub header_h: f32,
    pub row_h: f32,
    /// The frozen column of row numbers.
    pub number_w: f32,
    /// The strip under the rows where the sideways scrollbar lies. It keeps rows, their fills and the focus ring of a
    /// cell off the island's round corners.
    pub foot_h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hit {
    Cell(usize, usize),
    RowNumber(usize),
    Header(usize),
    /// The sort mark of a header, which has its own press.
    Sort(usize),
    /// The right edge of a column, in its header.
    Edge(usize),
    Corner,
    Nothing,
}

/// The column that holds `x`, measured from the start of the first column.
fn column_at(offsets: &[f32], scale: f32, x: f32) -> Option<usize> {
    let cols = offsets.len().saturating_sub(1);
    let col = offsets[1..].partition_point(|&end| end * scale <= x);
    (x >= 0.0 && col < cols).then_some(col)
}

impl Geometry {
    /// The width and height cells scroll in.
    pub fn view(&self) -> (f32, f32) {
        ((self.width - self.number_w).max(0.0), (self.height - self.header_h - self.foot_h).max(0.0))
    }

    /// What is at `(x, y)` from the grid's corner. In a column of `numeric` the sort mark stands at the left.
    pub fn hit(&self, offsets: &[f32], numeric: &[bool], scale: f32, scroll: (f32, f64), rows: usize, (x, y): (f32, f32)) -> Hit {
        if x < 0.0 || y < 0.0 || x >= self.width || y >= self.height {
            return Hit::Nothing;
        }
        let along = x - self.number_w + scroll.0;
        if y < self.header_h {
            if x < self.number_w {
                return Hit::Corner;
            }
            let grab = EDGE_GRAB * scale;
            let cols = offsets.len().saturating_sub(1);
            // The edge nearest the pointer, also just past the last column.
            let next = offsets[1..].partition_point(|&end| end * scale < along - grab);
            if next < cols && (offsets[next + 1] * scale - along).abs() <= grab {
                return Hit::Edge(next);
            }
            let on_mark = |col: usize| match numeric.get(col) {
                Some(true) => along < (offsets[col] + SORT_W) * scale,
                _ => along >= (offsets[col + 1] - SORT_W) * scale,
            };
            return match column_at(offsets, scale, along) {
                Some(col) if on_mark(col) => Hit::Sort(col),
                Some(col) => Hit::Header(col),
                None => Hit::Nothing,
            };
        }
        let row = self.row_at(f64::from(y - self.header_h) + scroll.1);
        if y >= self.height - self.foot_h || row >= rows {
            return Hit::Nothing;
        }
        if x < self.number_w {
            return Hit::RowNumber(row);
        }
        column_at(offsets, scale, along).map_or(Hit::Nothing, |col| Hit::Cell(row, col))
    }

    /// The row that holds `down`, measured from the start of the first row.
    fn row_at(&self, down: f64) -> usize {
        (down / f64::from(self.row_h)) as usize
    }

    /// The row and column nearest to `(x, y)`, for a drag: a pointer outside the cells takes the one at the edge.
    pub fn nearest(&self, offsets: &[f32], scale: f32, scroll: (f32, f64), rows: usize, x: f32, y: f32) -> (usize, usize) {
        let (view_w, view_h) = self.view();
        let down = f64::from((y - self.header_h).clamp(0.0, (view_h - 1.0).max(0.0))) + scroll.1;
        let along = (x - self.number_w).clamp(0.0, (view_w - 1.0).max(0.0)) + scroll.0;
        let cols = offsets.len().saturating_sub(1);
        let row = self.row_at(down).min(rows.saturating_sub(1));
        let col = offsets[1..].partition_point(|&end| end * scale <= along).min(cols.saturating_sub(1));
        (row, col)
    }

    /// How far `(x, y)` is beyond the cells, on each axis.
    pub fn past(&self, x: f32, y: f32) -> (f32, f32) {
        let beyond = |at: f32, from: f32, to: f32| (at - from).min(0.0) + (at - to).max(0.0);
        (beyond(x, self.number_w, self.width), beyond(y, self.header_h, self.height - self.foot_h))
    }
}

#[cfg(test)]
#[path = "data_grid_layout_tests.rs"]
mod tests;
