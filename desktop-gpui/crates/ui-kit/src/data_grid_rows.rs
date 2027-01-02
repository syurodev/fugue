//! The elements of one frame of the data grid: a row and its cells, and what the header (`data_grid_header.rs`)
//! shares with them. Only what is in view is built.

use std::ops::Range;

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Div, MouseButton, Role, SharedString, Stateful, WeakEntity};
use gpui_kit_assets::IconName as Lucide;

use crate::data_grid::DataGrid;
use crate::data_grid_layout::Geometry;
use crate::data_grid_select::Selection;
use crate::data_grid_source::SelectionKind;
use crate::data_grid_source::{CellTone, GridEvent, GridRect, GridSource};
use crate::data_grid_text::{shown, spoken, word};
use crate::data_grid_widths::{CELL_PAD, PILL_PAD};
use crate::rows::tabular_figures;
use crate::theme::{Tokens, RADIUS_SM, TEXT_CAPTION};
use crate::widgets::lucide;
use crate::{px, screen_px};

/// The height of the text in the pill of NULL and empty.
const PILL_LINE: f32 = 14.0;

/// What the parts of one frame are drawn from.
pub(crate) struct Frame<'a, S: GridSource> {
    pub source: &'a S,
    pub grid: WeakEntity<DataGrid<S>>,
    pub geometry: Geometry,
    /// Design pixels.
    pub offsets: &'a [f32],
    /// The columns whose values stand on the right.
    pub numeric: &'a [bool],
    pub scale: f32,
    pub scroll_x: f32,
    pub cols: Range<usize>,
    pub selection: Option<Selection>,
    pub rect: Option<GridRect>,
    pub focused: bool,
    /// Whether labels for a screen reader are worth building.
    pub spoken: bool,
    pub cx: &'a App,
}

impl<S: GridSource> Frame<'_, S> {
    /// Column `col` as a box in the scrolled part of a row.
    pub(crate) fn column_box(&self, col: usize) -> Div {
        let left = self.offsets[col] * self.scale - self.scroll_x;
        let width = (self.offsets[col + 1] - self.offsets[col]) * self.scale;
        div().absolute().top_0().h_full().left(screen_px(left)).w(screen_px(width))
    }

    pub(crate) fn fill(&self) -> gpui::Hsla {
        let t = Tokens::of(self.cx);
        if self.focused {
            t.cell.selected
        } else {
            t.selected_wash
        }
    }

    /// The ring of the cell the keyboard stands on.
    fn ring(&self) -> Div {
        let ring = Tokens::of(self.cx).cell.ring;
        div().absolute().inset_0().border_2().border_color(ring)
    }

    /// A row's two parts: the frozen one at the left and the scrolled one, clipped to what is right of it.
    pub(crate) fn line(&self, frozen: impl IntoElement, cells: Vec<AnyElement>) -> [AnyElement; 2] {
        let (view_w, _) = self.geometry.view();
        let scrolled = div().absolute().top_0().h_full().left(screen_px(self.geometry.number_w)).w(screen_px(view_w)).overflow_hidden();
        [frozen.into_any_element(), scrolled.children(cells).into_any_element()]
    }

    pub(crate) fn frozen(&self, id: &'static str) -> Stateful<Div> {
        let t = Tokens::of(self.cx);
        div()
            .id(id)
            .absolute()
            .top_0()
            .left_0()
            .h_full()
            .w(screen_px(self.geometry.number_w))
            .flex()
            .items_center()
            .justify_end()
            .pr(px(CELL_PAD))
            .border_r_1()
            .border_color(t.border_subtle)
            .text_color(t.fg_subtle)
            .font_features(tabular_figures())
    }

    pub fn row(&self, row: usize) -> AnyElement {
        let t = Tokens::of(self.cx);
        let selected = self.rect.as_ref().is_some_and(|r| r.rows.contains(&row));
        let whole = selected && self.selection.is_some_and(|s| matches!(s.mode, SelectionKind::Rows | SelectionKind::All));
        let on_number = self.focused && self.selection.is_some_and(|s| s.mode == SelectionKind::Rows && s.focus.row == row);
        let number = self
            .frozen("number")
            .role(Role::RowHeader)
            .aria_column_index(0)
            .aria_selected(whole)
            .when(self.spoken, |el| el.aria_label(format!("Row {}", row + 1)))
            .when(on_number, |el| el.aria_active_descendant())
            .when(whole, |el| el.bg(self.fill()).text_color(t.fg))
            .child((row + 1).to_string())
            .when(on_number, |el| el.child(self.ring()));
        let cells = self.cols.clone().map(|col| self.cell(row, col)).collect();
        div()
            .id(("row", row))
            // Read by the tests of where rows are painted; nothing in a release build.
            .debug_selector(|| format!("row-{row}"))
            .role(Role::Row)
            .aria_row_index(row + 1)
            .aria_selected(whole)
            .relative()
            .size_full()
            .border_b_1()
            .border_color(t.border_subtle)
            .hover(|s| s.bg(t.fill_soft))
            .children(self.line(number, cells))
            .into_any_element()
    }

    fn cell(&self, row: usize, col: usize) -> AnyElement {
        let t = Tokens::of(self.cx);
        let cell = self.source.cell(row, col);
        let (written, cut_here) = shown(&cell.text, cell.tone);
        let cut = cut_here || cell.cut;
        let selected = self.rect.as_ref().is_some_and(|r| r.rows.contains(&row) && r.cols.contains(&col));
        let cursor = self.focused
            && self
                .selection
                .is_some_and(|s| matches!(s.mode, SelectionKind::Cells | SelectionKind::All) && s.focus.row == row && s.focus.col == col);
        let color = match cell.tone {
            CellTone::Normal => t.cell.normal,
            CellTone::Null => t.cell.null,
            CellTone::Empty => t.cell.empty,
            CellTone::Number => t.cell.number,
            CellTone::Muted => t.cell.muted,
            CellTone::Error => t.cell.error,
        };
        // The grid's own word stands in a pill: the text "NULL" does not.
        let is_word = cell.text.is_empty() && word(cell.tone).is_some();
        let numeric = self.numeric.get(col).copied().unwrap_or_default();
        let end = numeric || cell.tone == CellTone::Number;
        let text = SharedString::from(written.as_ref().to_owned());
        let words = if is_word {
            let pill = div().px(px(PILL_PAD)).rounded(px(RADIUS_SM)).border_1().border_color(t.cell.pill).truncate();
            let pill = pill.text_size(px(TEXT_CAPTION)).line_height(px(PILL_LINE)).text_color(color).child(text);
            div().flex_1().min_w_0().flex().when(end, |el| el.justify_end()).child(pill)
        } else {
            let line = div().flex_1().min_w_0().truncate().text_color(color).child(text);
            line.when(end, |el| el.text_right().font_features(tabular_figures()))
        };
        self.column_box(col)
            .id(("cell", col))
            .role(Role::GridCell)
            .aria_column_index(col + 1)
            .aria_selected(selected)
            .when(self.spoken, |el| el.aria_label(spoken(&written, cell.tone, is_word, cut)))
            .when(cursor, |el| el.aria_active_descendant())
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(CELL_PAD))
            .border_r_1()
            .border_color(t.border_subtle)
            .when(selected, |el| el.bg(self.fill()))
            .when(cell.tone == CellTone::Error, |el| el.child(lucide(Lucide::CircleAlert, 12.0, self.cx).text_color(color).flex_shrink_0()))
            .child(words)
            .when(cut, |el| el.child(lucide(Lucide::Scissors, 12.0, self.cx).text_color(t.fg_subtle).flex_shrink_0()))
            .when(cell.jump, |el| {
                let grid = self.grid.clone();
                let btn = div()
                    .id(("fk-jump", row.wrapping_mul(1024).wrapping_add(col)))
                    .role(Role::Button)
                    .aria_label("Open referenced row")
                    .cursor_pointer()
                    .flex_shrink_0()
                    .w(px(18.0))
                    .h(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_SM))
                    .text_color(t.fg_muted)
                    .hover(|s| s.bg(t.selected_wash).text_color(t.status_info))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        grid.update(cx, |_, cx| cx.emit(GridEvent::Jump { row, col })).ok();
                    })
                    .child(lucide(Lucide::ArrowUpRight, 12.0, self.cx));
                el.child(btn)
            })
            .when(cursor, |el| el.child(self.ring()))
            .into_any_element()
    }
}
