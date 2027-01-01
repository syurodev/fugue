//! The elements of one frame of the data grid: the header, a row, the line after the last row. Only what is in view
//! is built.

use std::ops::Range;

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, Div, FontWeight, Role, SharedString, Stateful, WeakEntity};
use gpui_kit_assets::IconName as Lucide;

use crate::data_grid::DataGrid;
use crate::data_grid_layout::{Geometry, EDGE_GRAB, SORT_W};
use crate::data_grid_select::{Mode, Selection};
use crate::data_grid_source::{CellTone, ColumnHead, GridEvent, GridRect, GridSource, SortOrder};
use crate::data_grid_text::{shown, spoken};
use crate::data_grid_widths::CELL_PAD;
use crate::rows::tabular_figures;
use crate::theme::{Tokens, RADIUS_ISLAND, TEXT_CAPTION};
use crate::widgets::{lucide, ICON_SM};
use crate::{px, screen_px};

/// The tint of selected cells while the grid has the keyboard.
const SELECTED_TINT: f32 = 0.16;

/// What the parts of one frame are drawn from.
pub(crate) struct Frame<'a, S: GridSource> {
    pub source: &'a S,
    pub grid: WeakEntity<DataGrid<S>>,
    pub geometry: Geometry,
    /// Design pixels.
    pub offsets: &'a [f32],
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
    fn column_box(&self, col: usize) -> Div {
        let left = self.offsets[col] * self.scale - self.scroll_x;
        let width = (self.offsets[col + 1] - self.offsets[col]) * self.scale;
        div().absolute().top_0().h_full().left(screen_px(left)).w(screen_px(width))
    }

    fn fill(&self) -> gpui::Hsla {
        let t = Tokens::of(self.cx);
        if self.focused {
            t.status_info.opacity(SELECTED_TINT)
        } else {
            t.selected_wash
        }
    }

    /// The ring of the cell or header the keyboard stands on.
    fn ring(&self) -> Div {
        let ring = Tokens::of(self.cx).row_cursor();
        div().absolute().inset_0().border_2().border_color(ring)
    }

    /// A row's two parts: the frozen one at the left and the scrolled one, clipped to what is right of it.
    fn line(&self, frozen: impl IntoElement, cells: Vec<AnyElement>) -> [AnyElement; 2] {
        let (view_w, _) = self.geometry.view();
        let scrolled = div().absolute().top_0().h_full().left(screen_px(self.geometry.number_w)).w(screen_px(view_w)).overflow_hidden();
        [frozen.into_any_element(), scrolled.children(cells).into_any_element()]
    }

    fn frozen(&self, id: &'static str) -> Stateful<Div> {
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

    pub fn header(&self) -> AnyElement {
        let t = Tokens::of(self.cx);
        let corner =
            self.frozen("corner").role(Role::ColumnHeader).aria_column_index(0).when(self.spoken, |el| el.aria_label("Row number"));
        let cells = self.cols.clone().map(|col| self.header_cell(col)).collect();
        div()
            .id("header")
            .role(Role::Row)
            .aria_row_index(0)
            .relative()
            .size_full()
            .bg(t.surface_base)
            .rounded_t(px(RADIUS_ISLAND - 2.0))
            .border_b_1()
            .border_color(t.border_subtle)
            .children(self.line(corner.child("#"), cells))
            .into_any_element()
    }

    fn header_cell(&self, col: usize) -> AnyElement {
        let t = Tokens::of(self.cx);
        let head = self.source.column(col);
        let selected = self.rect.as_ref().is_some_and(|r| r.cols.contains(&col))
            && self.selection.is_some_and(|s| matches!(s.mode, Mode::Cols | Mode::All));
        let cursor = self.focused && self.selection.is_some_and(|s| s.mode == Mode::Cols && s.focus.col == col);
        let name: SharedString = shown(head.name, CellTone::Normal).0.into_owned().into();
        let detail: Option<SharedString> = head.detail.map(|d| shown(d, CellTone::Normal).0.into_owned().into());
        let titles = div()
            .flex_1()
            .min_w_0()
            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name.clone()))
            .children(detail.clone().map(|d| div().truncate().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child(d)));
        self.column_box(col)
            .id(("column", col))
            .role(Role::ColumnHeader)
            .aria_column_index(col + 1)
            .aria_selected(selected)
            .when(self.spoken, |el| el.aria_label(header_label(&name, detail.as_deref(), &head)))
            .when(cursor, |el| el.aria_active_descendant())
            .flex()
            .items_center()
            .pl(px(CELL_PAD))
            .border_r_1()
            .border_color(t.border_subtle)
            .when(selected, |el| el.bg(self.fill()))
            .child(titles)
            .child(self.sort_mark(col, &name, head.sort))
            .when(cursor, |el| el.child(self.ring()))
            // Half of the grab zone of the edge; the press is read from its place.
            .child(div().absolute().top_0().right_0().h_full().w(px(EDGE_GRAB * 2.0)).cursor_col_resize())
            .into_any_element()
    }

    /// The sort target: its own press, apart from the header's, which selects the column.
    fn sort_mark(&self, col: usize, name: &str, sort: Option<SortOrder>) -> AnyElement {
        let t = Tokens::of(self.cx);
        let icon = match sort {
            Some(SortOrder::Ascending) => lucide(Lucide::ArrowUp, ICON_SM, self.cx).text_color(t.fg),
            Some(SortOrder::Descending) => lucide(Lucide::ArrowDown, ICON_SM, self.cx).text_color(t.fg),
            None => lucide(Lucide::ArrowUpDown, ICON_SM, self.cx).text_color(t.fg_subtle.opacity(0.6)),
        };
        let grid = self.grid.clone();
        div()
            .id("sort")
            .role(Role::Button)
            .when(self.spoken, |el| el.aria_label(format!("Sort by {name}")))
            .flex_shrink_0()
            .h_full()
            .w(px(SORT_W))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(t.fill_soft))
            .child(icon)
            .on_click(move |event: &ClickEvent, _, cx| {
                // The mark moves with the edge, so a resize that began over it ends on it again.
                let pointer = matches!(event, ClickEvent::Mouse(_));
                grid.update(cx, |grid, cx| {
                    if !(pointer && grid.edge_pressed) {
                        cx.emit(GridEvent::Sort { col });
                    }
                })
                .ok();
            })
            .into_any_element()
    }

    pub fn row(&self, row: usize) -> AnyElement {
        let t = Tokens::of(self.cx);
        let selected = self.rect.as_ref().is_some_and(|r| r.rows.contains(&row));
        let whole = selected && self.selection.is_some_and(|s| matches!(s.mode, Mode::Rows | Mode::All));
        let on_number = self.focused && self.selection.is_some_and(|s| s.mode == Mode::Rows && s.focus.row == row);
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
            && self.selection.is_some_and(|s| matches!(s.mode, Mode::Cells | Mode::All) && s.focus.row == row && s.focus.col == col);
        let (color, slanted) = match cell.tone {
            CellTone::Normal => (t.cell.normal, false),
            CellTone::Null => (t.cell.null, true),
            CellTone::Empty => (t.cell.empty, true),
            CellTone::Number => (t.cell.number, false),
            CellTone::Muted => (t.cell.muted, false),
            CellTone::Error => (t.cell.error, false),
        };
        let words = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(color)
            .when(slanted, |el| el.italic())
            .when(cell.tone == CellTone::Number, |el| el.text_right().font_features(tabular_figures()))
            .child(SharedString::from(written.as_ref().to_owned()));
        self.column_box(col)
            .id(("cell", col))
            .role(Role::GridCell)
            .aria_column_index(col + 1)
            .aria_selected(selected)
            .when(self.spoken, |el| el.aria_label(spoken(&written, cell.tone, cut)))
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
            .when(cursor, |el| el.child(self.ring()))
            .into_any_element()
    }
}

fn header_label(name: &str, detail: Option<&str>, head: &ColumnHead) -> String {
    let mut label = name.to_owned();
    if let Some(detail) = detail {
        label.push_str(", ");
        label.push_str(detail);
    }
    match head.sort {
        Some(SortOrder::Ascending) => label.push_str(", sorted ascending"),
        Some(SortOrder::Descending) => label.push_str(", sorted descending"),
        None => {}
    }
    label
}
