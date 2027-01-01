//! What the pointer and the keys do to the data grid.

use std::time::Duration;

use gpui::{Context, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, Task, Window};

use crate::context_menu::is_menu_key;
use crate::data_grid::DataGrid;
use crate::data_grid_layout::{auto_step, Hit};
use crate::data_grid_select::{Mode, Move, Pos, Selection};
use crate::data_grid_source::{GridEvent, GridSource};
use crate::{scale, screen_px};

/// How often a drag held past the edge scrolls.
const AUTO_EVERY: Duration = Duration::from_millis(16);

/// A press that is still held.
pub(crate) enum Drag {
    /// A range of cells, rows or columns; `at` is the pointer in window coordinates.
    Select { mode: Mode, at: Point<Pixels>, scrolling: Option<Task<()>> },
    /// A column's edge, taken at `from_x` when it was `from_width` design pixels wide.
    Resize { col: usize, from_x: Pixels, from_width: f32 },
}

impl<S: GridSource> DataGrid<S> {
    /// The pointer from the grid's corner.
    fn local(&self, at: Point<Pixels>) -> (f32, f32) {
        ((at.x - self.origin.x).as_f32(), (at.y - self.origin.y).as_f32())
    }

    fn hit(&self, at: Point<Pixels>) -> Hit {
        let (x, y) = self.local(at);
        self.geometry.hit(self.model.offsets(), scale(), self.scroll.at(), self.model.rows(), x, y)
    }

    pub(crate) fn change(&mut self, selection: Option<Selection>, cx: &mut Context<Self>) {
        if self.model.select(selection) {
            cx.emit(GridEvent::Selected(self.model.rect()));
        }
        cx.notify();
    }

    fn press(&mut self, mode: Mode, pos: Pos, extend: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.change(Some(Selection::press(self.model.selection(), mode, pos, extend)), cx);
        self.drag = Some(Drag::Select { mode, at, scrolling: None });
    }

    /// The first row and column wholly in view, where the keyboard starts.
    fn first_in_view(&self) -> Pos {
        let (x, y) = self.scroll.at();
        let row = (y / self.geometry.row_h.max(1.0)).ceil() as usize;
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
        match hit {
            Hit::Cell(row, col) => {
                self.press(Mode::Cells, Pos { row, col }, extend, event.position, cx);
                if event.click_count == 2 {
                    cx.emit(GridEvent::Activate { row, col });
                }
            }
            Hit::RowNumber(row) => self.press(Mode::Rows, Pos { row, col: first.col }, extend, event.position, cx),
            Hit::Header(col) => self.press(Mode::Cols, Pos { row: first.row, col }, extend, event.position, cx),
            Hit::Edge(col) if event.click_count == 2 => self.fit_column(col, cx),
            Hit::Edge(col) => {
                let from_width = self.model.widths().get(col).copied().unwrap_or_default();
                self.drag = Some(Drag::Resize { col, from_x: event.position.x, from_width });
            }
            Hit::Corner => self.change(Some(Selection::all(self.model.selection())), cx),
            // The sort mark takes its own click.
            Hit::Sort(_) | Hit::Nothing => {}
        }
    }

    /// A right press asks for the menu of a cell. One outside the selection selects what is under it first.
    fn right_press(&mut self, hit: Hit, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (row, col, mode) = match hit {
            Hit::Cell(row, col) => (row, col, Mode::Cells),
            Hit::RowNumber(row) => (row, self.first_in_view().col.min(self.model.cols().saturating_sub(1)), Mode::Rows),
            _ => return,
        };
        let inside = self.model.rect().is_some_and(|r| r.rows.contains(&row) && r.cols.contains(&col));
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
            None => {}
        }
    }

    /// Takes the range to the row and column under the pointer.
    fn select_to_pointer(&mut self, cx: &mut Context<Self>) {
        let Some(Drag::Select { mode, at, .. }) = &self.drag else { return };
        let (mode, (x, y)) = (*mode, self.local(*at));
        let (row, col) = self.geometry.nearest(self.model.offsets(), scale(), self.scroll.at(), self.model.rows(), x, y);
        let Some(mut selection) = self.model.selection() else { return };
        let to = match mode {
            Mode::Rows => Pos { row, col: selection.focus.col },
            Mode::Cols => Pos { row: selection.focus.row, col },
            Mode::Cells | Mode::All => Pos { row, col },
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
        let x = if *mode == Mode::Rows { 0.0 } else { auto_step(past_x) };
        let y = if *mode == Mode::Cols { 0.0 } else { auto_step(past_y) };
        (x, y)
    }

    fn scroll_with_drag(&mut self, cx: &mut Context<Self>) {
        let moves = self.drag_step() != (0.0, 0.0);
        let Some(Drag::Select { scrolling, .. }) = &mut self.drag else { return };
        if !moves {
            *scrolling = None;
        } else if scrolling.is_none() {
            *scrolling = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(AUTO_EVERY).await;
                let going = this.update(cx, |grid, cx| {
                    let (x, y) = grid.drag_step();
                    // At the end of the rows there is nothing more to draw.
                    if grid.scroll.by(x, y) {
                        grid.select_to_pointer(cx);
                        cx.notify();
                    }
                });
                if going.is_err() {
                    break;
                }
            }));
        }
    }

    pub(crate) fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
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

    pub(crate) fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A control inside the grid (the retry slot) keeps its keys.
        if !self.focus.is_focused(window) {
            return;
        }
        if is_menu_key(event) {
            cx.stop_propagation();
            return self.menu_at_cursor(cx);
        }
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        if mods.alt || mods.function {
            return;
        }
        let (jump, extend) = (mods.secondary(cx), mods.shift);
        let by = match (stroke.key.as_str(), jump) {
            ("up", false) => Move::Up,
            ("down", false) => Move::Down,
            ("left", false) => Move::Left,
            ("right", false) => Move::Right,
            ("up", true) => Move::Top,
            ("down", true) => Move::Bottom,
            ("left", true) | ("home", false) => Move::RowStart,
            ("right", true) | ("end", false) => Move::RowEnd,
            ("home", true) => Move::First,
            ("end", true) => Move::Last,
            ("pageup", false) => Move::PageUp,
            ("pagedown", false) => Move::PageDown,
            ("a", true) if !extend => return self.select_all(cx),
            ("c", true) if !extend => return self.copy(cx),
            ("escape", false) if self.model.selection().is_some() || self.drag.is_some() => {
                cx.stop_propagation();
                self.drag = None;
                return self.change(None, cx);
            }
            ("enter", false) => return self.enter(cx),
            // The spreadsheet keys that take the whole column or row.
            ("space", _) if mods.control && !extend => return self.whole(Mode::Cols, cx),
            ("space", false) if extend => return self.whole(Mode::Rows, cx),
            _ => return,
        };
        cx.stop_propagation();
        let (_, view_h) = self.geometry.view();
        let page = ((view_h / self.geometry.row_h.max(1.0)) as usize).saturating_sub(1);
        let (rows, cols) = (self.model.rows(), self.model.cols());
        let moved = Selection::moved(self.model.selection(), by, extend, self.first_in_view(), rows, cols, page);
        self.change(moved, cx);
        self.reveal_cursor();
    }

    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.change(Some(Selection::all(self.model.selection())), cx);
    }

    pub(crate) fn copy(&mut self, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if let Some(rect) = self.model.rect() {
            cx.emit(GridEvent::Copy(rect));
        }
    }

    fn enter(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.model.selection() else { return };
        cx.stop_propagation();
        let Pos { row, col } = selection.focus;
        match selection.mode {
            Mode::Cols => cx.emit(GridEvent::Sort { col }),
            _ if self.model.rect().is_some() => cx.emit(GridEvent::Activate { row, col }),
            _ => {}
        }
    }

    fn whole(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let Some(selection) = self.model.selection() else { return };
        cx.stop_propagation();
        self.change(Some(Selection { mode, anchor: selection.focus, focus: selection.focus }), cx);
    }

    /// Scrolls the least that shows what the keyboard stands on.
    pub(crate) fn reveal_cursor(&mut self) {
        let Some(selection) = self.model.selection() else { return };
        let Pos { row, col } = selection.focus;
        let row = (selection.mode != Mode::Cols).then_some(row);
        let col = (selection.mode != Mode::Rows).then_some(col);
        self.reveal(row, col);
    }

    /// The menu of the cell the keyboard stands on, opened under it.
    fn menu_at_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.model.selection() else { return };
        if self.model.rect().is_none() {
            return;
        }
        let Pos { row, col } = selection.focus;
        self.reveal(Some(row), Some(col));
        let (x, y) = self.scroll.at();
        let geometry = self.geometry;
        let (view_w, view_h) = geometry.view();
        let left = (self.model.offsets()[col] * scale() - x).clamp(0.0, view_w);
        let under = ((row + 1) as f32 * geometry.row_h - y).clamp(0.0, view_h);
        let at = Point { x: self.origin.x + screen_px(geometry.number_w + left), y: self.origin.y + screen_px(geometry.header_h + under) };
        cx.emit(GridEvent::Menu { row, col, at });
        cx.notify();
    }
}
