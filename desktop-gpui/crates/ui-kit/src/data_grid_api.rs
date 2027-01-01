//! What a module may do to the data grid besides giving it rows: read, set and show the selection, fit a column.

use gpui::Context;

use crate::data_grid::DataGrid;
use crate::data_grid_layout::{reveal, visible_rows, COL_MAX, SAMPLE_ROWS};
use crate::data_grid_select::{Mode, Pos, Selection};
use crate::data_grid_source::{GridRect, GridSource};
use crate::data_grid_widths::Measure;
use crate::{px, scale};

/// The room left past the last row and column for the scrollbar that lies over them, in design pixels.
pub(crate) const BAR_ROOM: f32 = 12.0;

impl<S: GridSource> DataGrid<S> {
    pub fn selected(&self) -> Option<GridRect> {
        self.model.rect()
    }

    /// Selects `rect`, kept inside the rows and columns there are: all of both is everything, all columns is rows, all
    /// rows is columns. `None`, an empty rectangle or one past the end clears. `GridEvent::Selected` tells of a change.
    pub fn set_selection(&mut self, rect: Option<GridRect>, cx: &mut Context<Self>) {
        let to = rect.and_then(|rect| Selection::of(&rect, self.model.rows(), self.model.cols()));
        self.change(to, cx);
    }

    /// Scrolls the least that shows a row, a column or both, as the next frame is laid out.
    pub fn reveal(&mut self, row: Option<usize>, col: Option<usize>, cx: &mut Context<Self>) {
        self.reveal_next = Some((row, col));
        cx.notify();
    }

    /// Makes a column as wide as its header, its first rows and those in view need, as a double press on its edge
    /// does. The width is then the user's: new results of the same columns keep it.
    pub fn fit(&mut self, col: usize, cx: &mut Context<Self>) {
        self.fit_columns(col..col.saturating_add(1), cx);
    }

    pub(crate) fn fit_columns(&mut self, cols: std::ops::Range<usize>, cx: &mut Context<Self>) {
        let mut measure = Measure::new(cx);
        let (_, view_h) = self.geometry.view();
        for col in cols {
            let source = self.source.read(cx);
            // The source may have shrunk without saying so.
            let rows = self.model.rows().min(source.rows());
            if col >= self.model.cols().min(source.columns()) {
                break;
            }
            let seen = visible_rows(self.scroll.at().1, view_h, self.geometry.row_h, rows);
            let width = measure.column(source, col, (0..rows.min(SAMPLE_ROWS)).chain(seen), COL_MAX);
            self.model.set_width(col, width);
        }
        cx.notify();
    }

    /// Scrolls at once, by the last frame's measures. Nothing a scrollbar lies over counts as shown; under the rows
    /// the bar has a strip of its own.
    pub(crate) fn bring(&mut self, row: Option<usize>, col: Option<usize>) {
        let (mut x, mut y) = self.scroll.at();
        let (view_w, view_h) = self.geometry.view();
        if let Some(row) = row.filter(|_| self.model.rows() > 0) {
            let (row, height) = (row.min(self.model.rows() - 1), f64::from(self.geometry.row_h));
            y = reveal(y, f64::from(view_h), row as f64 * height, height);
        }
        let col = col.map(|col| col.min(self.model.cols().saturating_sub(1)));
        if let Some(&[start, end]) = col.and_then(|col| self.model.offsets().get(col..col + 2)) {
            let view = view_w - if self.bar_beside { f32::from(px(BAR_ROOM)) } else { 0.0 };
            let (start, width) = (f64::from(start * scale()), f64::from((end - start) * scale()));
            x = reveal(f64::from(x), f64::from(view), start, width) as f32;
        }
        self.scroll.to(x, y);
    }

    /// Scrolls the least that shows what the keyboard stands on.
    pub(crate) fn reveal_cursor(&mut self) {
        let Some(selection) = self.model.selection() else { return };
        let Pos { row, col } = selection.focus;
        let row = (selection.mode != Mode::Cols).then_some(row);
        let col = (selection.mode != Mode::Rows).then_some(col);
        self.bring(row, col);
    }
}
