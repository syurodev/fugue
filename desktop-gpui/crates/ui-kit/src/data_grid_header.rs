//! The header of the data grid: a name, a type line, the sort mark, and the edges that resize.

use gpui::prelude::*;
use gpui::{div, AnyElement, ClickEvent, Div, FontWeight, Role, SharedString};
use gpui_kit_assets::IconName as Lucide;

use crate::data_grid_layout::{EDGE_GRAB, SORT_W};
use crate::data_grid_rows::Frame;
use crate::data_grid_source::SelectionKind;
use crate::data_grid_source::{CellTone, ColumnHead, GridEvent, GridSource, SortOrder};
use crate::data_grid_text::shown;
use crate::data_grid_widths::CELL_PAD;
use crate::theme::{Tokens, RADIUS_ISLAND, TEXT_CAPTION};
use crate::widgets::{lucide, ICON_SM};
use crate::{px, screen_px};

/// The hover of a header cell, which its sort mark listens to.
const HEAD: &str = "grid-head";

impl<S: GridSource> Frame<'_, S> {
    pub fn header(&self) -> AnyElement {
        let t = Tokens::of(self.cx);
        let corner =
            self.frozen("corner").role(Role::ColumnHeader).aria_column_index(0).when(self.spoken, |el| el.aria_label("Row number"));
        let mut cells: Vec<AnyElement> = self.cols.clone().map(|col| self.header_cell(col)).collect();
        // Over the cells: one strip of `EDGE_GRAB` on each side of an edge, as the press is read. The column left of
        // the first in view may still show its edge.
        let grab = EDGE_GRAB * self.scale;
        cells.extend((self.cols.start.saturating_sub(1)..self.cols.end).map(|col| {
            let edge = self.offsets[col + 1] * self.scale - self.scroll_x;
            let strip = div().absolute().top_0().h_full().left(screen_px(edge - grab)).w(screen_px(grab * 2.0));
            strip.cursor_col_resize().into_any_element()
        }));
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

    /// `el` over a header cell, short of the grid's right edge and round where it reaches the island's corner.
    fn over(&self, col: usize, el: Div) -> Div {
        let (view_w, _) = self.geometry.view();
        let radius = f32::from(px(RADIUS_ISLAND - 1.0));
        let past = self.offsets[col + 1] * self.scale - self.scroll_x - view_w;
        let el = el.absolute().top_0().bottom_0().left_0().right(screen_px(past.max(0.0)));
        el.when(past > -radius, |el| el.rounded_tr(screen_px(radius)))
    }

    fn header_cell(&self, col: usize) -> AnyElement {
        let t = Tokens::of(self.cx);
        let head = self.source.column(col);
        let selected = self.rect.as_ref().is_some_and(|r| r.cols.contains(&col))
            && self.selection.is_some_and(|s| matches!(s.mode, SelectionKind::Columns | SelectionKind::All));
        let cursor = self.focused && self.selection.is_some_and(|s| s.mode == SelectionKind::Columns && s.focus.col == col);
        let numeric = head.numeric;
        let name: SharedString = shown(head.name, CellTone::Normal).0.into_owned().into();
        let detail: Option<SharedString> = head.detail.map(|d| shown(d, CellTone::Normal).0.into_owned().into());
        // The quieter line is under 4.5:1 on the selected fill.
        let quiet = if selected { t.fg_muted } else { t.fg_subtle };
        let titles = div()
            .flex_1()
            .min_w_0()
            .when(numeric, |el| el.text_right())
            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name.clone()))
            .children(detail.clone().map(|d| div().truncate().text_size(px(TEXT_CAPTION)).text_color(quiet).child(d)));
        let mark = self.sort_mark(col, &name, head.sort, cursor);
        let (first, last) = if numeric { (mark, titles.into_any_element()) } else { (titles.into_any_element(), mark) };
        self.column_box(col)
            .id(("column", col))
            .group(HEAD)
            .role(Role::ColumnHeader)
            .aria_column_index(col + 1)
            .aria_selected(selected)
            .when(self.spoken, |el| el.aria_label(header_label(&name, detail.as_deref(), &head)))
            .when(cursor, |el| el.aria_active_descendant())
            .flex()
            .items_center()
            .map(|el| if numeric { el.pr(px(CELL_PAD)) } else { el.pl(px(CELL_PAD)) })
            .border_r_1()
            .border_color(t.border_subtle)
            .when(selected, |el| el.child(self.over(col, div()).bg(self.fill())))
            .child(first)
            .child(last)
            .when(cursor, |el| el.child(self.over(col, div()).border_2().border_color(t.cell.ring)))
            .into_any_element()
    }

    /// The sort target: its own press, apart from the header's, which selects the column. Its mark shows for the sorted
    /// column, under the pointer and with the keyboard on the column; its room is always there.
    fn sort_mark(&self, col: usize, name: &str, sort: Option<SortOrder>, cursor: bool) -> AnyElement {
        let t = Tokens::of(self.cx);
        let (icon, color) = match sort {
            Some(SortOrder::Ascending) => (Lucide::ArrowUp, t.fg),
            Some(SortOrder::Descending) => (Lucide::ArrowDown, t.fg),
            None => (Lucide::ArrowUpDown, t.fg_subtle),
        };
        let quiet = sort.is_none() && !cursor;
        let mark = div().when(quiet, |el| el.opacity(0.0).group_hover(HEAD, |s| s.opacity(1.0)));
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
            .child(mark.child(lucide(icon, ICON_SM, self.cx).text_color(color)))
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
