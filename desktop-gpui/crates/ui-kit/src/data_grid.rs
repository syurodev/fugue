//! The data grid (FUG-453): rows and columns both virtual, a header and a column of row numbers that stay, a cell,
//! range, row or column selection, columns that resize. The rules are pure (`data_grid_model.rs`, `_select`, `_layout`,
//! `_text`); the view draws what is in view and no more.
//!
//! How a module uses it:
//!
//! ```ignore
//! let rows = cx.new(|_| Page::default());                 // `impl GridSource for Page`: sizes, headers, one cell
//! let grid = cx.new(|cx| DataGrid::new(rows.clone(), "Result", cx).retry_slot(|_, _| retry_button()));
//! cx.subscribe_in(&grid, window, |this, _, event: &GridEvent, window, cx| match event {
//!     GridEvent::Copy(rect) => this.copy(rect, cx),       // the module makes the text
//!     GridEvent::NearEnd => this.load_next_page(cx),
//!     _ => {}                                             // Activate, Menu, Sort, Selected
//! }).detach();
//! rows.update(cx, |rows, cx| { rows.append(page); cx.notify() });   // a new result also bumps `generation()`
//! ```
//!
//! Keys, while the grid has the focus: arrows, Shift to extend, Ctrl/Cmd to jump to the edge; Home/End, with Ctrl/Cmd
//! to the first and last cell; PageUp/PageDown; Ctrl/Cmd+A and +C; Escape; Enter; Shift+F10 or Menu; Ctrl+Space and
//! Shift+Space for the column and the row. Nothing moves on scroll, resize or selection.
//!
//! Owner: the Kit layer (FUG-453). Callers: none yet but the demo.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    div, point, size, transparent_black, AnyElement, App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton,
    Pixels, Point, Role, SharedString, Subscription, Window,
};
use gpui_component::input::{Copy, SelectAll};
use gpui_component::scroll::Scrollbar;
use gpui_kit_assets::IconName as Lucide;

use crate::data_grid_body::{GridBody, Part};
use crate::data_grid_input::Drag;
use crate::data_grid_layout::{reveal, visible_cols, visible_rows, Geometry, SAMPLE_ROWS};
use crate::data_grid_model::GridModel;
use crate::data_grid_rows::Frame;
use crate::data_grid_scroll::GridScroll;
use crate::data_grid_source::{GridEvent, GridRect, GridSource, GridStatus};
use crate::data_grid_widths::Measure;
use crate::section::EmptyState;
use crate::theme::{Tokens, GRID_HEADER_H, GRID_HEADER_TYPED_H, GRID_NUMBER_W, GRID_ROW_H, RADIUS_ISLAND, TEXT_SM};
use crate::widgets::{spinner, ICON_SM};
use crate::{appear::waiting_rows, px, scale, screen_px};

/// The height of the line after the last row that says a page is coming or did not come.
const FOOTER_H: f32 = 40.0;
/// The room left past the last row and column for the scrollbar that lies over them.
const BAR_ROOM: f32 = 12.0;
/// The width of a digit of a row number.
const DIGIT_W: f32 = 8.0;

type Slot = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

pub struct DataGrid<S: GridSource> {
    pub(crate) source: Entity<S>,
    pub(crate) model: GridModel,
    pub(crate) scroll: GridScroll,
    /// As the last frame laid it out.
    pub(crate) geometry: Geometry,
    pub(crate) origin: Point<Pixels>,
    pub(crate) focus: FocusHandle,
    pub(crate) drag: Option<Drag>,
    /// The last press took a column's edge: its release is no click on the sort mark under it.
    pub(crate) edge_pressed: bool,
    /// Whether a header has a second line.
    typed: bool,
    label: SharedString,
    empty_text: SharedString,
    retry: Option<Slot>,
    _watch: Subscription,
}

impl<S: GridSource> EventEmitter<GridEvent> for DataGrid<S> {}

impl<S: GridSource> Focusable for DataGrid<S> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<S: GridSource> DataGrid<S> {
    /// A grid over `source`; `label` is what a screen reader calls it.
    pub fn new(source: Entity<S>, label: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let watch = cx.observe(&source, |this, _, cx| this.sync(cx));
        let mut grid = Self {
            source,
            model: GridModel::default(),
            scroll: GridScroll::default(),
            geometry: Geometry::default(),
            origin: Point::default(),
            focus: cx.focus_handle().tab_stop(true),
            drag: None,
            edge_pressed: false,
            typed: false,
            label: label.into(),
            empty_text: "No rows".into(),
            retry: None,
            _watch: watch,
        };
        grid.sync(cx);
        grid
    }

    /// What is said where there are no rows.
    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    /// The control that tries a failed load again, drawn beside its message.
    pub fn retry_slot(mut self, slot: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.retry = Some(Rc::new(slot));
        self
    }

    pub fn selected(&self) -> Option<GridRect> {
        self.model.rect()
    }

    /// Takes the source as it is now.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let mut measure = Measure::new(cx);
        let source = self.source.read(cx);
        let (rows, cols) = (source.rows(), source.columns());
        let names = (0..cols).map(|col| source.column(col).name.to_owned()).collect();
        self.typed = (0..cols).any(|col| source.column(col).detail.is_some());
        let synced = self.model.sync(source.generation(), rows, names, |col| measure.column(source, col, 0..rows.min(SAMPLE_ROWS)));
        if synced.replaced {
            self.scroll.to(0.0, 0.0);
            self.drag = None;
        }
        if synced.reselected {
            cx.emit(GridEvent::Selected(self.model.rect()));
        }
        cx.notify();
    }

    /// A double press on a column's edge: as wide as its header, its first rows and those in view need.
    pub(crate) fn fit_column(&mut self, col: usize, cx: &mut Context<Self>) {
        let mut measure = Measure::new(cx);
        let rows = self.model.rows();
        let (_, view_h) = self.geometry.view();
        let seen = visible_rows(self.scroll.at().1, view_h, self.geometry.row_h, rows);
        let width = measure.column(self.source.read(cx), col, (0..rows.min(SAMPLE_ROWS)).chain(seen));
        self.model.set_width(col, width);
        cx.notify();
    }

    /// Scrolls the least that shows a row, a column, or both.
    pub(crate) fn reveal(&mut self, row: Option<usize>, col: Option<usize>) {
        let (mut x, mut y) = self.scroll.at();
        let (view_w, view_h) = self.geometry.view();
        if let Some(row) = row {
            y = reveal(y, view_h, row as f32 * self.geometry.row_h, self.geometry.row_h);
        }
        if let Some(&[start, end]) = col.and_then(|col| self.model.offsets().get(col..col + 2)) {
            x = reveal(x, view_w, start * scale(), (end - start) * scale());
        }
        self.scroll.to(x, y);
    }

    fn header_h(&self) -> f32 {
        match (self.model.cols(), self.typed) {
            (0, _) => 0.0,
            (_, true) => f32::from(px(GRID_HEADER_TYPED_H)),
            (_, false) => f32::from(px(GRID_HEADER_H)),
        }
    }

    /// Places this frame: takes the size it was given and builds what is in view.
    pub(crate) fn lay_out(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Part> {
        let (rows, cols) = (self.model.rows(), self.model.cols());
        let digits = rows.max(1).ilog10() + 1;
        let geometry = Geometry {
            width: bounds.size.width.as_f32(),
            height: bounds.size.height.as_f32(),
            header_h: self.header_h(),
            row_h: f32::from(px(GRID_ROW_H)),
            number_w: if cols == 0 { 0.0 } else { f32::from(px(GRID_NUMBER_W.max(DIGIT_W * (digits + 2) as f32))) },
        };
        (self.geometry, self.origin) = (geometry, bounds.origin);
        let status = self.source.read(cx).status();
        let footer = rows > 0 && matches!(status, GridStatus::LoadingMore | GridStatus::Failed(_));
        let footer_h = if footer { f32::from(px(FOOTER_H)) } else { 0.0 };

        let (view_w, view_h) = geometry.view();
        let wide = self.model.offsets().last().copied().unwrap_or_default() * scale();
        let tall = rows as f32 * geometry.row_h + footer_h;
        let room = f32::from(px(BAR_ROOM));
        // Room for a bar only where there is something to scroll to.
        let content =
            size(screen_px(if wide > view_w { wide + room } else { wide }), screen_px(if tall > view_h { tall + room } else { tall }));
        let cells = Bounds::new(
            bounds.origin + point(screen_px(geometry.number_w), screen_px(geometry.header_h)),
            size(screen_px(view_w), screen_px(view_h)),
        );
        self.scroll.lay_out(cells, content);

        let (scroll_x, scroll_y) = self.scroll.at();
        let seen = visible_rows(scroll_y, view_h, geometry.row_h, rows);
        if status == GridStatus::Ready && self.model.near_end(seen.end) {
            cx.emit(GridEvent::NearEnd);
        }
        let frame = Frame {
            source: self.source.read(cx),
            grid: cx.weak_entity(),
            geometry,
            offsets: self.model.offsets(),
            scale: scale(),
            scroll_x,
            cols: visible_cols(self.model.offsets(), scale(), scroll_x, view_w),
            selection: self.model.selection(),
            rect: self.model.rect(),
            focused: self.focus.is_focused(window),
            spoken: window.is_a11y_active() || cfg!(test),
            cx,
        };
        let below =
            Bounds::new(bounds.origin + point(Pixels::ZERO, screen_px(geometry.header_h)), size(bounds.size.width, screen_px(view_h)));
        let row_size = size(bounds.size.width, screen_px(geometry.row_h));
        let mut parts = Vec::with_capacity(seen.len() + 2);
        if cols > 0 {
            let header = size(bounds.size.width, screen_px(geometry.header_h));
            parts.push(Part { element: frame.header(), origin: bounds.origin, size: header, clip: bounds });
        }
        for row in seen {
            let origin = below.origin + point(Pixels::ZERO, screen_px(row as f32 * geometry.row_h - scroll_y));
            parts.push(Part { element: frame.row(row), origin, size: row_size, clip: below });
        }
        if footer {
            let origin = below.origin + point(Pixels::ZERO, screen_px(rows as f32 * geometry.row_h - scroll_y));
            let size = size(bounds.size.width, screen_px(footer_h));
            if origin.y < below.bottom() {
                parts.push(Part { element: self.footer(&status, window, cx), origin, size, clip: below });
            }
        }
        parts
    }

    fn footer(&self, status: &GridStatus, window: &mut Window, cx: &mut App) -> AnyElement {
        let retry = matches!(status, GridStatus::Failed(_)).then(|| self.retry.as_ref().map(|slot| slot(window, cx))).flatten();
        let t = Tokens::of(cx);
        let line = div().id("footer").size_full().flex().items_center().justify_center().gap_2().text_color(t.fg_muted);
        match status {
            GridStatus::Failed(message) => {
                let icon = crate::widgets::lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(t.status_danger);
                line.role(Role::Alert).child(icon).child(div().min_w_0().truncate().child(message.clone())).children(retry)
            }
            _ => line.role(Role::Status).child(spinner(ICON_SM, t.fg_muted)).child("Loading more rows"),
        }
        .into_any_element()
    }

    /// What stands in the place of the rows when there are none.
    fn without_rows(&self, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let status = self.source.read(cx).status();
        if self.model.rows() > 0 {
            return None;
        }
        let place = div().absolute().left_0().right_0().bottom_0().top(screen_px(self.header_h())).overflow_hidden();
        let body = match status {
            GridStatus::Loading => waiting_rows("grid-loading", "Loading rows", cx).into_any_element(),
            GridStatus::Failed(message) => {
                let retry = self.retry.as_ref().map(|slot| slot(window, cx));
                let failed = EmptyState::new(Lucide::CircleAlert, "Could not load rows").description(message);
                crate::centered_scroll("grid-failed", retry.into_iter().fold(failed, EmptyState::action))
            }
            GridStatus::Ready | GridStatus::LoadingMore => {
                crate::centered_scroll("grid-empty", EmptyState::new(Lucide::Table2, self.empty_text.clone()))
            }
        };
        Some(place.child(body).into_any_element())
    }
}

impl<S: GridSource> Render for DataGrid<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let without = self.without_rows(window, cx);
        let t = Tokens::of(cx);
        let (rows, cols) = (self.model.rows(), self.model.cols());
        div()
            .id(("data-grid", cx.entity_id()))
            .role(Role::Grid)
            .aria_label(self.label.clone())
            // The header is a row, and the row numbers are a column.
            .aria_row_count(rows + 1)
            .aria_column_count(cols + 1)
            .key_context("DataGrid")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            // The grid fills an island, and a clip is a rectangle: the ring and the fills round their own corners.
            .rounded(px(RADIUS_ISLAND - 1.0))
            .border_1()
            .border_color(transparent_black())
            .focus_visible(|s| s.border_color(t.row_cursor()))
            .bg(t.canvas_bg)
            .text_size(px(TEXT_SM))
            .text_color(t.fg)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_scroll(cx.listener(Self::wheel))
            .child(div().absolute().inset_0().child(GridBody(cx.entity())))
            .when(rows > 0, |el| el.child(div().absolute().inset_0().child(Scrollbar::new(&self.scroll))))
            .children(without)
    }
}

#[cfg(test)]
#[path = "data_grid_tests.rs"]
mod tests;
