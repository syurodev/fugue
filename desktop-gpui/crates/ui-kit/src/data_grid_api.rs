//! What a module may do to the data grid besides giving it rows: read, set and show the selection, fit a column.

use gpui::Context;
use gpui_component::scroll::Scrollbar;

use crate::data_grid::DataGrid;
use crate::data_grid_layout::{reveal, visible_rows, COL_MAX, SAMPLE_ROWS};
use crate::data_grid_select::Pos;
use crate::data_grid_source::{GridEvent, GridSelection, GridSource, SelectionKind};
use crate::data_grid_widths::Measure;
use crate::scale;

/// The room a scrollbar takes: past the last row and column, in screen pixels. The Kit's bar does not zoom.
pub(crate) fn bar_room() -> f32 {
    Scrollbar::width().as_f32()
}

impl<S: GridSource> DataGrid<S> {
    /// The selection; one just set is given back as it was asked for, until it is taken.
    pub fn selected(&self) -> Option<GridSelection> {
        if let Some(asked) = &self.select_next {
            return asked.clone();
        }
        let rect = self.model.rect()?;
        Some(GridSelection { kind: self.model.selection()?.mode, rect })
    }

    /// Selects, or with `None` clears. It is taken once the grid has seen the source as it is now, with the next frame
    /// or the source's next notice, so that rows added or replaced in the same breath are there to be selected. What
    /// does not fit the rows and columns is cut to them; with no cell left it clears. `GridEvent::Selected` tells of a
    /// change.
    pub fn set_selection(&mut self, selection: Option<GridSelection>, cx: &mut Context<Self>) {
        self.select_next = Some(selection);
        cx.notify();
    }

    /// Takes what `set_selection` asked for, and tells of a change in the selected cells, `changed` or its own.
    pub(crate) fn take_selection(&mut self, changed: bool, cx: &mut Context<Self>) {
        let applied = self.select_next.take().is_some_and(|asked| self.model.apply(asked.as_ref()));
        if changed || applied {
            cx.emit(GridEvent::Selected(self.model.rect()));
        }
    }

    /// Scrolls the least that shows a row, a column or both, as the next frame is laid out.
    pub fn reveal(&mut self, row: Option<usize>, col: Option<usize>, cx: &mut Context<Self>) {
        self.reveal_next = Some((row, col));
        cx.notify();
    }

    /// Makes a column as wide as its header, its first rows and those in view need, as a double press on its edge
    /// does. The width is then the user's: new results of the same columns keep it. It reads the source, so it may not
    /// be called inside an update of the source.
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
            let view = view_w - if self.bar_beside { bar_room() } else { 0.0 };
            let (start, width) = (f64::from(start * scale()), f64::from((end - start) * scale()));
            x = reveal(f64::from(x), f64::from(view), start, width) as f32;
        }
        self.scroll.to(x, y);
    }

    /// Scrolls the least that shows what the keyboard stands on.
    pub(crate) fn reveal_cursor(&mut self) {
        if let Some((row, col)) = self.cursor_place() {
            self.bring(row, col);
        }
    }

    /// The row, column or both that the keyboard stands on.
    pub(crate) fn cursor_place(&self) -> Option<(Option<usize>, Option<usize>)> {
        let selection = self.model.selection()?;
        let Pos { row, col } = selection.focus;
        let row = (selection.mode != SelectionKind::Columns).then_some(row);
        Some((row, (selection.mode != SelectionKind::Rows).then_some(col)))
    }
}
