//! The data grid (FUG-453): rows and columns both virtual, a header and a column of row numbers that stay, a cell,
//! range, row or column selection, columns that resize. The rules are pure (`data_grid_model.rs`, `_select`, `_layout`,
//! `_text`); the view draws what is in view and no more.
//!
//! How a module uses it:
//!
//! ```ignore
//! let rows = cx.new(|_| Page::default());                 // `impl GridSource for Page`: sizes, heads, one cell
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
//! Shift+Space for the column and the row; with columns selected, Alt+Left and Alt+Right to narrow and widen them,
//! Alt+Enter to fit them, Enter to sort. Nothing moves on scroll, resize or selection.
//!
//! Besides the events, a module may `set_selection`, `reveal` and `fit` (`data_grid_api.rs`).
//!
//! Owner: the Kit layer (FUG-453). Callers: none yet but the demo.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    div, point, size, transparent_black, AnyElement, App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton,
    Pixels, Point, Role, SharedString, Subscription, Window,
};
use gpui_component::input::{Copy, SelectAll};
use gpui_component::scroll::Scrollbar;

use crate::data_grid_api::BAR_ROOM;
use crate::data_grid_body::{GridBody, Part};
use crate::data_grid_input::Drag;
use crate::data_grid_layout::{visible_cols, visible_rows, Geometry, COL_AUTO};
use crate::data_grid_model::{GridModel, Shape};
use crate::data_grid_rows::Frame;
use crate::data_grid_scroll::GridScroll;
use crate::data_grid_source::{GridEvent, GridSource, GridStatus};
use crate::data_grid_widths::Measure;
use crate::theme::{Tokens, GRID_HEADER_H, GRID_HEADER_TYPED_H, GRID_NUMBER_W, GRID_ROW_H, RADIUS_ISLAND, TEXT_SM};
use crate::{px, scale, screen_px};

/// The height of the line after the last row that says a page is coming or did not come.
const FOOTER_H: f32 = 40.0;
/// The strip under the rows (see `Geometry::foot_h`).
const FOOT_H: f32 = 12.0;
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
    /// The text size the last frame was laid out at.
    laid_scale: Option<f32>,
    /// The last frame had a scrollbar over the right edge.
    pub(crate) bar_beside: bool,
    /// What `reveal` asked for, shown by the next frame.
    pub(crate) reveal_next: Option<(Option<usize>, Option<usize>)>,
    /// Frames painted, so that a drag knows the grid is still on show.
    pub(crate) painted: Cell<u64>,
    pub(crate) focus: FocusHandle,
    pub(crate) drag: Option<Drag>,
    /// What ends the drag when no release will come.
    pub(crate) drag_watch: Option<[Subscription; 2]>,
    /// The last press took a column's edge: its release is no click on the sort mark under it.
    pub(crate) edge_pressed: bool,
    /// Whether a header has a second line.
    typed: bool,
    label: SharedString,
    pub(crate) empty_text: SharedString,
    pub(crate) retry: Option<Slot>,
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
            laid_scale: None,
            bar_beside: false,
            reveal_next: None,
            painted: Cell::new(0),
            focus: cx.focus_handle().tab_stop(true),
            drag: None,
            drag_watch: None,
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

    /// The control that tries a failed load again, drawn beside its message. The slot is called while the grid draws:
    /// it must not read or update the grid.
    pub fn retry_slot(mut self, slot: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.retry = Some(Rc::new(slot));
        self
    }

    /// Takes the source as it is now.
    pub(crate) fn sync(&mut self, cx: &mut Context<Self>) {
        let mut measure = Measure::new(cx);
        let source = self.source.read(cx);
        let cols = source.columns();
        let heads: Vec<_> = (0..cols).map(|col| source.column(col)).collect();
        self.typed = heads.iter().any(|head| head.detail.is_some());
        let shape = Shape {
            generation: source.generation(),
            rows: source.rows(),
            names: heads.iter().map(|head| head.name.to_owned()).collect(),
            numeric: heads.iter().map(|head| head.numeric).collect(),
            failed: matches!(source.status(), GridStatus::Failed(_)),
            held: self.drag.is_some(),
        };
        let synced = self.model.sync(shape, |col, rows| measure.column(source, col, rows, COL_AUTO));
        if synced.replaced {
            self.scroll.to(0.0, 0.0);
            (self.drag, self.drag_watch) = (None, None);
        }
        if synced.reselected {
            cx.emit(GridEvent::Selected(self.model.rect()));
        }
        cx.notify();
    }

    pub(crate) fn header_h(&self) -> f32 {
        match (self.model.cols(), self.typed) {
            (0, _) => 0.0,
            (_, true) => f32::from(px(GRID_HEADER_TYPED_H)),
            (_, false) => f32::from(px(GRID_HEADER_H)),
        }
    }

    /// Places this frame: takes the size it was given and builds what is in view.
    pub(crate) fn lay_out(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Part> {
        let scale = scale();
        if let Some(before) = self.laid_scale.replace(scale).filter(|before| *before != scale) {
            self.scroll.rescale(scale / before);
        }
        let source = self.source.read(cx);
        // The source may have shrunk without saying so: nothing that is gone is asked for.
        let rows = self.model.rows().min(source.rows());
        let cols = self.model.cols().min(source.columns());
        let status = source.status();
        let digits = rows.max(1).ilog10() + 1;
        let geometry = Geometry {
            width: bounds.size.width.as_f32(),
            height: bounds.size.height.as_f32(),
            header_h: self.header_h(),
            row_h: f32::from(px(GRID_ROW_H)),
            number_w: if cols == 0 { 0.0 } else { f32::from(px(GRID_NUMBER_W.max(DIGIT_W * (digits + 2) as f32))) },
            foot_h: if cols == 0 { 0.0 } else { f32::from(px(FOOT_H)) },
        };
        (self.geometry, self.origin) = (geometry, bounds.origin);
        let footer = rows > 0 && !matches!(status, GridStatus::Ready);
        let footer_h = if footer { f32::from(px(FOOTER_H)) } else { 0.0 };

        let (view_w, view_h) = geometry.view();
        let wide = self.model.offsets().get(cols).copied().unwrap_or_default() * scale;
        let tall = rows as f64 * f64::from(geometry.row_h) + f64::from(footer_h);
        self.bar_beside = tall > f64::from(view_h);
        // Past the last column, room for the bar that lies over the right edge.
        let width = wide + if self.bar_beside { f32::from(px(BAR_ROOM)) } else { 0.0 };
        let cells = Bounds::new(
            bounds.origin + point(screen_px(geometry.number_w), screen_px(geometry.header_h)),
            size(screen_px(view_w), screen_px(view_h + geometry.foot_h)),
        );
        self.scroll.lay_out(cells, width, tall + f64::from(geometry.foot_h));
        if let Some((row, col)) = self.reveal_next.take() {
            self.bring(row, col);
        }

        let (scroll_x, scroll_y) = self.scroll.at();
        let seen = visible_rows(scroll_y, view_h, geometry.row_h, rows);
        if status == GridStatus::Ready && self.model.near_end(seen.end) {
            cx.emit(GridEvent::NearEnd);
        }
        let offsets = &self.model.offsets()[..(cols + 1).min(self.model.offsets().len())];
        let frame = Frame {
            source: self.source.read(cx),
            grid: cx.weak_entity(),
            geometry,
            offsets,
            numeric: self.model.numeric(),
            scale,
            scroll_x,
            cols: visible_cols(offsets, scale, scroll_x, view_w),
            selection: self.model.selection(),
            rect: self.model.rect(),
            focused: self.focus.is_focused(window),
            spoken: window.is_a11y_active(),
            cx,
        };
        let below =
            Bounds::new(bounds.origin + point(Pixels::ZERO, screen_px(geometry.header_h)), size(bounds.size.width, screen_px(view_h)));
        // Where a row stands from the top of the view. Taken apart in `f64`, so that a far row is placed exactly.
        let top = |row: usize| below.origin + point(Pixels::ZERO, screen_px((row as f64 * f64::from(geometry.row_h) - scroll_y) as f32));
        let row_size = size(bounds.size.width, screen_px(geometry.row_h));
        let mut parts = Vec::with_capacity(seen.len() + 2);
        if cols > 0 {
            let header = size(bounds.size.width, screen_px(geometry.header_h));
            parts.push(Part { element: frame.header(), origin: bounds.origin, size: header, clip: bounds });
        }
        for row in seen {
            parts.push(Part { element: frame.row(row), origin: top(row), size: row_size, clip: below });
        }
        if footer && top(rows).y < below.bottom() {
            let size = size(bounds.size.width, screen_px(footer_h));
            parts.push(Part { element: self.footer(&status, window, cx), origin: top(rows), size, clip: below });
        }
        parts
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
