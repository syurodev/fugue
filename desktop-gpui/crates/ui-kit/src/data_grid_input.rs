//! What the pointer and the wheel do to the data grid, and the drag that a press starts.

use std::time::Duration;

use gpui::{Context, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, Task, Window};

use crate::data_grid::DataGrid;
use crate::data_grid_layout::{auto_step, Hit};
use crate::data_grid_select::{Pos, Selection};
use crate::data_grid_source::SelectionKind;
use crate::data_grid_source::{GridEvent, GridSource};
use crate::scale;

/// How often a drag held past the edge scrolls.
const AUTO_EVERY: Duration = Duration::from_millis(16);
/// After so many steps with no frame painted (half a second), the grid is not on show any more.
const LOST_STEPS: u32 = 30;
/// How long after a press no column grows: a second press of a double press finds what the first did.
const DOUBLE_PRESS: Duration = Duration::from_millis(500);

/// A press that is still held.
pub(crate) enum Drag {
    /// A range of cells, rows or columns; `at` is the pointer in window coordinates.
    Select { mode: SelectionKind, at: Point<Pixels>, scrolling: Option<Task<()>> },
    /// A column's edge, taken at `from_x` when it was `from_width` design pixels wide.
    Resize { col: usize, from_x: Pixels, from_width: f32 },
    /// A sort mark or the corner: nothing follows the pointer, but no column moves while it is held.
    Press,
}

impl<S: GridSource> DataGrid<S> {
    /// The pointer from the grid's corner.
    fn local(&self, at: Point<Pixels>) -> (f32, f32) {
        ((at.x - self.origin.x).as_f32(), (at.y - self.origin.y).as_f32())
    }

    fn hit(&self, at: Point<Pixels>) -> Hit {
        let model = &self.model;
        self.geometry.hit(model.offsets(), model.numeric(), scale(), self.scroll.at(), model.rows(), self.local(at))
    }

    /// The user's own selection, which also ends one still asked for.
    pub(crate) fn change(&mut self, selection: Option<Selection>, cx: &mut Context<Self>) {
        self.select_next = None;
        if self.model.select(selection) {
            cx.emit(GridEvent::Selected(self.model.rect()));
        }
        cx.notify();
    }

    fn press(&mut self, mode: SelectionKind, pos: Pos, extend: bool, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.change(Some(Selection::press(self.model.selection(), mode, pos, extend)), cx);
        self.begin_drag(Drag::Select { mode, at, scrolling: None }, window, cx);
    }

    /// The release may never come: the keyboard may move the focus elsewhere, or another window may take over, which
    /// gpui tells as the same loss of the focus.
    fn begin_drag(&mut self, drag: Drag, window: &mut Window, cx: &mut Context<Self>) {
        self.drag = Some(drag);
        self.drag_watch = Some(cx.on_blur(&self.focus, window, |grid, _, cx| grid.end_drag(cx)));
    }

    /// The first row and column wholly in view, where the keyboard starts.
    pub(crate) fn first_in_view(&self) -> Pos {
        let (x, y) = self.scroll.at();
        let row = (y / f64::from(self.geometry.row_h.max(1.0))).ceil() as usize;
        let col = self.model.offsets().partition_point(|&start| start * scale() < x);
        Pos { row, col }
    }

    pub(crate) fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let hit = self.hit(event.position);
        self.edge_pressed = matches!(hit, Hit::Edge(_));
        if matches!(hit, Hit::Nothing) {
            return;
        }
        window.focus(&self.focus, cx);
        window.prevent_default();
        let (extend, right) = (event.modifiers.shift, event.button == MouseButton::Right);
        if right {
            return self.right_press(hit, event.position, cx);
        }
        let first = self.first_in_view();
        let at = event.position;
        match hit {
            Hit::Cell(row, col) => {
                self.press(SelectionKind::Cells, Pos { row, col }, extend, at, window, cx);
                if event.click_count == 2 {
                    cx.emit(GridEvent::Activate { row, col });
                }
            }
            Hit::RowNumber(row) => self.press(SelectionKind::Rows, Pos { row, col: first.col }, extend, at, window, cx),
            Hit::Header(col) => self.press(SelectionKind::Columns, Pos { row: first.row, col }, extend, at, window, cx),
            Hit::Edge(col) if event.click_count == 2 => self.fit(col, cx),
            Hit::Edge(col) => {
                let from_width = self.model.widths().get(col).copied().unwrap_or_default();
                self.begin_drag(Drag::Resize { col, from_x: at.x, from_width }, window, cx);
            }
            Hit::Corner => {
                self.change(Some(Selection::all(self.model.selection(), first)), cx);
                self.begin_drag(Drag::Press, window, cx);
            }
            // The sort mark takes its own click.
            Hit::Sort(_) => self.begin_drag(Drag::Press, window, cx),
            Hit::Nothing => {}
        }
    }

    /// A right press asks for the menu of a cell. One outside the selection selects what is under it first.
    fn right_press(&mut self, hit: Hit, at: Point<Pixels>, cx: &mut Context<Self>) {
        let cols = self.model.cols();
        let rect = self.model.rect();
        let (row, col, mode, inside) = match hit {
            Hit::Cell(row, col) => (row, col, SelectionKind::Cells, rect.is_some_and(|r| r.rows.contains(&row) && r.cols.contains(&col))),
            // A row is inside a selection that has all of it, wherever the view stands sideways.
            Hit::RowNumber(row) => {
                let col = self.first_in_view().col.min(cols.saturating_sub(1));
                (row, col, SelectionKind::Rows, rect.is_some_and(|r| r.rows.contains(&row) && r.cols == (0..cols)))
            }
            _ => return,
        };
        if !inside {
            self.change(Some(Selection::press(None, mode, Pos { row, col }, false)), cx);
        }
        cx.emit(GridEvent::Menu { row, col, at });
    }

    pub(crate) fn pointer_moved(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_none() {
            return;
        }
        // The release was missed.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.end_drag(cx);
        }
        match &mut self.drag {
            Some(Drag::Resize { col, from_x, from_width }) => {
                let (col, width) = (*col, *from_width + (event.position.x - *from_x).as_f32() / scale());
                self.model.set_width(col, width);
                cx.notify();
            }
            Some(Drag::Select { at, .. }) => {
                *at = event.position;
                self.select_to_pointer(cx);
                self.scroll_with_drag(cx);
            }
            Some(Drag::Press) | None => {}
        }
    }

    /// Takes the range to the row and column under the pointer.
    fn select_to_pointer(&mut self, cx: &mut Context<Self>) {
        let Some(Drag::Select { mode, at, .. }) = &self.drag else { return };
        let (mode, (x, y)) = (*mode, self.local(*at));
        let (row, col) = self.geometry.nearest(self.model.offsets(), scale(), self.scroll.at(), self.model.rows(), x, y);
        let Some(mut selection) = self.model.selection() else { return };
        let to = match mode {
            SelectionKind::Rows => Pos { row, col: selection.focus.col },
            SelectionKind::Columns => Pos { row: selection.focus.row, col },
            SelectionKind::Cells | SelectionKind::All => Pos { row, col },
        };
        if to != selection.focus {
            selection.focus = to;
            self.change(Some(selection), cx);
        }
    }

    /// How far this drag scrolls each step, by how far past the cells the pointer is.
    fn drag_step(&self) -> (f32, f32) {
        let Some(Drag::Select { mode, at, .. }) = &self.drag else { return (0.0, 0.0) };
        let (x, y) = self.local(*at);
        let (past_x, past_y) = self.geometry.past(x, y);
        let x = if *mode == SelectionKind::Rows { 0.0 } else { auto_step(past_x) };
        let y = if *mode == SelectionKind::Columns { 0.0 } else { auto_step(past_y) };
        (x, y)
    }

    pub(crate) fn scroll_with_drag(&mut self, cx: &mut Context<Self>) {
        let moves = self.drag_step() != (0.0, 0.0);
        let mut seen = self.painted.get();
        let Some(Drag::Select { scrolling, .. }) = &mut self.drag else { return };
        if !moves {
            *scrolling = None;
        } else if scrolling.is_none() {
            *scrolling = Some(cx.spawn(async move |this, cx| {
                let mut unpainted = 0;
                loop {
                    cx.background_executor().timer(AUTO_EVERY).await;
                    let going = this.update(cx, |grid, cx| {
                        let now = grid.painted.get();
                        unpainted = if now == seen { unpainted + 1 } else { 0 };
                        seen = now;
                        // A grid that is not painted hears no release.
                        if unpainted >= LOST_STEPS {
                            grid.end_drag(cx);
                            return false;
                        }
                        grid.drag_on(cx)
                    });
                    if !matches!(going, Ok(true)) {
                        break;
                    }
                }
            }));
        }
    }

    /// One step of a drag past the edge. False once there is nothing further to scroll to: a move starts it again.
    fn drag_on(&mut self, cx: &mut Context<Self>) -> bool {
        let (x, y) = self.drag_step();
        if self.scroll.by(x, y) {
            self.select_to_pointer(cx);
            cx.notify();
            return true;
        }
        // Rows have come that no frame has laid out yet: go on once it has.
        if self.model.rows() != self.laid_rows {
            return true;
        }
        if let Some(Drag::Select { scrolling, .. }) = &mut self.drag {
            *scrolling = None;
        }
        false
    }

    pub(crate) fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_none() {
            return;
        }
        self.drag_watch = None;
        self.settle(cx);
        cx.notify();
    }

    /// Holds the columns still for a double press, then lets rows that came meanwhile widen them.
    fn settle(&mut self, cx: &mut Context<Self>) {
        self.settling = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DOUBLE_PRESS).await;
            this.update(cx, |grid, cx| {
                grid.settling = None;
                if grid.model.unsampled() {
                    grid.sync(cx);
                }
            })
            .ok();
        }));
    }

    pub(crate) fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let (mut x, mut y) = (delta.x.as_f32(), delta.y.as_f32());
        if event.modifiers.shift && x == 0.0 {
            (x, y) = (y, 0.0);
        }
        // One axis at a time, the one the hand means.
        if x.abs() > y.abs() {
            y = 0.0;
        } else {
            x = 0.0;
        }
        if self.scroll.by(-x, -y) {
            cx.stop_propagation();
            self.select_to_pointer(cx);
            cx.notify();
        }
    }
}
