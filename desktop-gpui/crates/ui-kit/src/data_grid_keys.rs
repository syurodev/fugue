//! What the keys do to the data grid, while it has them itself.

use gpui::{Context, KeyDownEvent, Window};

use crate::context_menu::is_menu_key;
use crate::data_grid::DataGrid;
use crate::data_grid_select::{Move, Pos, Selection};
use crate::data_grid_source::SelectionKind;
use crate::data_grid_source::{GridEvent, GridSource};
use crate::{scale, screen_px};

/// How far one key widens or narrows a column, in design pixels.
pub(crate) const WIDTH_STEP: f32 = 16.0;
/// How far one arrow moves the headers sideways when there are no rows, in design pixels.
const SIDE_STEP: f32 = 64.0;

impl<S: GridSource> DataGrid<S> {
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
        if mods.alt {
            if !(mods.control || mods.platform || mods.shift || mods.function) {
                self.column_key(&stroke.key, cx);
            }
            return;
        }
        if mods.function {
            return;
        }
        let (jump, extend) = (mods.secondary(cx), mods.shift);
        // With no rows there is nothing to move between: the arrows move the headers.
        if self.model.rows() == 0 && !jump && !extend && matches!(stroke.key.as_str(), "left" | "right") {
            cx.stop_propagation();
            let step = if stroke.key == "left" { -SIDE_STEP } else { SIDE_STEP };
            if self.scroll.by(step * scale(), 0.0) {
                cx.notify();
            }
            return;
        }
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
                self.end_drag(cx);
                return self.change(None, cx);
            }
            ("enter", false) => return self.enter(cx),
            ("enter", true) if !extend => return self.follow(cx),
            // The spreadsheet keys that take the whole column or row.
            ("space", _) if mods.control && !extend => return self.whole(SelectionKind::Columns, cx),
            ("space", false) if extend => return self.whole(SelectionKind::Rows, cx),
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

    /// While columns are selected: Alt+Left and Alt+Right narrow and widen them, Alt+Enter fits them.
    fn column_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let (Some(Selection { mode: SelectionKind::Columns, .. }), Some(rect)) = (self.model.selection(), self.model.rect()) else {
            return;
        };
        let step = match key {
            "left" => -WIDTH_STEP,
            "right" => WIDTH_STEP,
            "enter" => 0.0,
            _ => return,
        };
        cx.stop_propagation();
        if step == 0.0 {
            self.fit_columns(rect.cols, cx);
        } else {
            for col in rect.cols {
                let width = self.model.widths().get(col).copied().unwrap_or_default();
                self.model.set_width(col, width + step);
            }
            cx.notify();
        }
        // The frame that knows the new widths shows it: this one still ends where the content did.
        self.reveal_next = self.cursor_place();
    }

    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.change(Some(Selection::all(self.model.selection(), self.first_in_view())), cx);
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
            SelectionKind::Columns => cx.emit(GridEvent::Sort { col }),
            _ if self.model.rect().is_some() => cx.emit(GridEvent::Activate { row, col }),
            _ => {}
        }
    }

    /// The jump arrow of the cell the keyboard stands on. A cell without one leaves the key to the module and the app.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(Selection { mode: SelectionKind::Cells, focus: Pos { row, col }, .. }) = self.model.selection() else { return };
        if self.model.rect().is_some() && self.source.read(cx).cell(row, col).jump {
            cx.stop_propagation();
            cx.emit(GridEvent::Jump { row, col });
        }
    }

    fn whole(&mut self, mode: SelectionKind, cx: &mut Context<Self>) {
        let Some(selection) = self.model.selection() else { return };
        cx.stop_propagation();
        self.change(Some(Selection { mode, anchor: selection.focus, focus: selection.focus }), cx);
    }

    /// The menu of the cell the keyboard stands on, opened under it.
    fn menu_at_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.model.selection() else { return };
        if self.model.rect().is_none() {
            return;
        }
        let Pos { row, col } = selection.focus;
        self.bring(Some(row), Some(col));
        let (x, y) = self.scroll.at();
        let geometry = self.geometry;
        let (view_w, view_h) = geometry.view();
        let left = (self.model.offsets()[col] * scale() - x).clamp(0.0, view_w);
        let under = ((row + 1) as f64 * f64::from(geometry.row_h) - y).clamp(0.0, f64::from(view_h)) as f32;
        let at =
            gpui::Point { x: self.origin.x + screen_px(geometry.number_w + left), y: self.origin.y + screen_px(geometry.header_h + under) };
        cx.emit(GridEvent::Menu { row, col, at });
        cx.notify();
    }
}
