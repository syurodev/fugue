//! The slot grid on screen: columns and rows with a 4px gap, one island per slot, and the gutters between them
//! that resize the weights when dragged. While a slot is maximized the others are not drawn at rest; their views stay in
//! the frame, so their scroll position and drafts are kept.

use std::cell::Cell;
use std::rc::Rc;

use fugue_store::{Slot, SlotId, SlotKind};
use gpui::prelude::*;
use gpui::{
    canvas, div, AnyElement, Bounds, Context, Decorations, DragMoveEvent, Edges, ElementId, Empty, Hsla, IntoElement, MouseDownEvent,
    Pixels, Point, Render, Stateful, Window,
};
use gpui_component::{h_flex, v_flex, window_paddings};
use ui_kit::{island, Tokens};

use crate::frame::AppFrame;
use crate::grid_drag::SlotDrag;
use crate::grid_geometry::slot_rects;
use crate::grid_motion::Fit;
use crate::grid_ops::hides;
use crate::rail::RAIL_WIDTH;
use crate::slot::{self, SlotCaps};
use ui_kit::px;

/// The space between slots, and the width of a gutter.
pub(crate) const GAP: f32 = 4.0;
/// How far a gutter's grab area reaches past its gap on each side.
const GRAB: f32 = 3.0;

/// Which gutter is being dragged: the one right of column `column` (a column gutter, `row` is `None`) or under
/// row `row` of `column`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Gutter {
    column: usize,
    row: Option<usize>,
}

/// The drag's ghost: nothing is drawn, the gutter itself shows the drag.
pub(crate) struct NoGhost;

impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Where the grid was last laid out, which the gutters need to turn a pointer position into a weight.
pub(crate) type GridBounds = Rc<Cell<Bounds<Pixels>>>;

/// A gap of `GAP` between two islands that can be grabbed: a column one is dragged left and right, a row one up and
/// down. The caller says what a drag moves.
pub(crate) fn gutter_bar(id: impl Into<ElementId>, column: bool, hover: Hsla) -> Stateful<gpui::Div> {
    let grab = div()
        .absolute()
        .when(column, |el| el.top_0().bottom_0().left(px(-GRAB)).right(px(-GRAB)))
        .when(!column, |el| el.left_0().right_0().top(px(-GRAB)).bottom(px(-GRAB)));
    div()
        .id(id)
        .relative()
        .flex_shrink_0()
        .when(column, |el| el.w(px(GAP)).h_full().cursor_col_resize())
        .when(!column, |el| el.h(px(GAP)).w_full().cursor_row_resize())
        .hover(move |s| s.bg(hover))
        .child(grab)
}

/// What the window's own frame takes of its width: under client decorations (Linux) `Root` insets the content by the
/// shadow and a 1px border on each side that is not tiled. The Kit gives the shadow (`paddings`), not the border.
fn frame_width(decorations: Decorations, paddings: Edges<Pixels>) -> f32 {
    let Decorations::Client { tiling } = decorations else { return 0.0 };
    let border = |tiled: bool| if tiled { 0.0 } else { 1.0 };
    f32::from(paddings.left + paddings.right) + border(tiling.left) + border(tiling.right)
}

/// Records where the element it is a child of was laid out.
fn measure(into: GridBounds) -> impl IntoElement {
    canvas(move |bounds, _, _| into.set(bounds), |_, _, _, _| {}).absolute().size_full()
}

impl AppFrame {
    /// The area right of the rail: the sidebar and the slot grid, or the two on their way.
    pub(crate) fn render_area(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_slot_focus(window, cx);
        // Read from the last frame, which still drew the slot this change hides.
        let hidden = hides(&self.grid, |id| self.slot_holds_focus(id, window, cx));
        if std::mem::take(&mut self.focus_request) || hidden {
            // After this frame: a slot whose module changed now is laid out by then, so its field can take focus.
            cx.defer_in(window, |this, window, cx| this.focus_active_slot(window, cx));
        }
        self.switches.retain(|id, _| self.grid.slot(*id).is_some());
        let area = measure(self.area_bounds.clone());
        let body: AnyElement = match self.render_moving(window, cx) {
            Some(moving) => moving,
            None => self.render_resting(window, cx),
        };
        div().relative().flex().flex_1().min_w_0().child(area).child(body)
    }

    /// The sidebar, when it is open, and the slots in the flex layout.
    fn render_resting(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let sidebar = self.sidebar_open.then(|| self.render_sidebar(window, cx).into_any_element());
        let grid = match self.grid.maximized().and_then(|id| self.grid.slot(id)) {
            Some(slot) => self.render_slot(slot, None, window, cx),
            None => self.render_columns(window, cx),
        };
        let grid = div().relative().flex().flex_1().min_w_0().child(measure(self.grid_bounds.clone())).child(grid);
        let edge = self.sidebar_open.then(|| self.sidebar_edge(cx));
        h_flex().size_full().items_stretch().children(sidebar).children(edge).child(grid).into_any_element()
    }

    fn render_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let layout = self.grid.columns().to_vec();
        let mut row = h_flex().size_full().items_stretch();
        for (c, column) in layout.iter().enumerate() {
            if c > 0 {
                row = row.child(self.gutter(Gutter { column: c - 1, row: None }, cx));
            }
            let mut col = v_flex().h_full().min_w_0().flex_1();
            col.style().flex_grow = Some(column.weight);
            for (r, cell) in column.rows.iter().enumerate() {
                if r > 0 {
                    col = col.child(self.gutter(Gutter { column: c, row: Some(r - 1) }, cx));
                }
                let mut slot = div().flex().flex_col().min_h_0().flex_1().child(self.render_slot(cell.slot, None, window, cx));
                slot.style().flex_grow = Some(cell.weight);
                col = col.child(slot);
            }
            row = row.child(col);
        }
        row.into_any_element()
    }

    /// `fit` is set while the slot moves: its body keeps the size it ends at.
    pub(crate) fn render_slot(&mut self, slot: Slot, fit: Option<Fit>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = slot.id;
        let caps = SlotCaps::of(&self.grid, id);
        let mut header = self.slot_header(slot, cx);
        header.narrow = slot::is_narrow(fit.as_ref().map_or_else(|| self.resting_width(id, window), Fit::laid_width));
        header.drag = caps.draggable.then(|| SlotDrag { id, icon: header.icon, title: header.title.clone() });
        let body = self.slot_body(slot, window, cx);
        let (width, height) = match &fit {
            Some(fit) => (fit.laid_width(), self.resting_height(id)),
            None => (self.resting_width(id, window), self.resting_height(id)),
        };
        let body = self.with_agent_notices(slot, body, width, height, window, cx);
        let body = self.switched(id, &mut header.swap, body, window, cx);
        let body = match fit {
            Some(fit) => fit.body(body),
            None => body,
        };
        let handle = self.slot_focus.get(&id).map(|f| f.handle.clone());
        let content = slot::slot(id, header, caps, body, &cx.entity().downgrade(), cx);
        // The active slot draws no ring (owner, 2026-12-21): every island keeps the same quiet border.
        let island = island(cx).flex_1().min_w_0().child(self.reveal.content(content));
        let highlight = self.drop_highlight(id, cx);
        let wrapped = div()
            .id(("slot", id.get() as usize))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _, cx| this.focus_slot(id, cx)))
            .when_some(handle, |el, handle| el.track_focus(&handle))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<SlotDrag>, _, cx| {
                let dragged = event.drag(cx).id;
                this.drag_over(dragged, id, event.bounds, event.event.position, cx);
            }))
            .on_drop(cx.listener(move |this, drag: &SlotDrag, window, cx| this.drop_on(drag.id, id, window, cx)))
            .child(island)
            .children(highlight);
        let wrapped = if slot.kind == SlotKind::Code { self.code_keys(wrapped, cx) } else { wrapped };
        wrapped.into_any_element()
    }

    /// The width a slot of the grid at rest has in this window. It is worked out from the window, not from the last
    /// layout, so a header is right in the frame that resizes it: the window's frame, the rail, the sidebar and the gaps
    /// take their room.
    pub(crate) fn resting_width(&self, id: SlotId, window: &Window) -> f32 {
        let gap = f32::from(px(GAP));
        let sidebar = if self.sidebar_open { f32::from(self.sidebar_width(window)) + gap } else { 0.0 };
        let frame = frame_width(window.window_decorations(), window_paddings(window));
        let grid = f32::from(window.viewport_size().width) - frame - f32::from(px(RAIL_WIDTH)) - 3.0 * gap - sidebar;
        if self.grid.maximized() == Some(id) {
            return grid;
        }
        // Only the width is wanted, so the height and the snap to device pixels do not matter.
        let rects = slot_rects(self.grid.columns(), grid, 0.0, gap, 1.0);
        rects.iter().find(|(at, _)| *at == id).map_or(0.0, |(_, rect)| rect.w)
    }

    /// The height a slot of the grid at rest has, by where the grid was last laid out.
    pub(crate) fn resting_height(&self, id: SlotId) -> f32 {
        let grid = f32::from(self.grid_bounds.get().size.height);
        if self.grid.maximized() == Some(id) {
            return grid;
        }
        let rects = slot_rects(self.grid.columns(), 0.0, grid, f32::from(px(GAP)), 1.0);
        rects.iter().find(|(at, _)| *at == id).map_or(0.0, |(_, rect)| rect.h)
    }

    /// The gap between two slots, wide enough to show and to grab; dragging it moves the boundary under the pointer.
    fn gutter(&self, gutter: Gutter, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let column_gutter = gutter.row.is_none();
        let id = ("gutter", gutter.column * 8 + gutter.row.unwrap_or(7));
        gutter_bar(id, column_gutter, Tokens::of(cx).selected_wash).on_drag(gutter, |_, _, _, cx| cx.new(|_| NoGhost)).on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<Gutter>, _, cx| {
                if *event.drag(cx) == gutter {
                    this.drag_gutter(gutter, event.event.position, cx);
                }
            }),
        )
    }

    /// Sets the weights so the gutter's boundary is under `pointer`: the weights of the slots on its sides change
    /// (their total stays), clamped by the model so none collapses.
    fn drag_gutter(&mut self, gutter: Gutter, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let bounds = self.grid_bounds.get();
        let columns = self.grid.columns();
        let (weights, along, extent, origin): (Vec<f32>, usize, f32, f32) = match gutter.row {
            None => (
                columns.iter().map(|c| c.weight).collect(),
                gutter.column,
                f32::from(bounds.size.width),
                f32::from(pointer.x - bounds.origin.x),
            ),
            Some(r) => match columns.get(gutter.column) {
                Some(col) => {
                    (col.rows.iter().map(|c| c.weight).collect(), r, f32::from(bounds.size.height), f32::from(pointer.y - bounds.origin.y))
                }
                None => return,
            },
        };
        // The bounds and the pointer are screen pixels, so the gap is taken at its drawn size.
        let gap = f32::from(px(GAP));
        let gaps = gap * (weights.len().saturating_sub(1)) as f32;
        let unit = (extent - gaps).max(1.0) / weights.iter().sum::<f32>().max(f32::EPSILON);
        // The boundary sits at: the weights before it, `along` gaps and half of its own gap.
        let before: f32 = weights.iter().take(along).sum();
        let want = (origin - gap / 2.0 - along as f32 * gap) / unit - before;
        let changed = match gutter.row {
            None => self.grid.resize_columns(along, want),
            Some(_) => self.grid.resize_rows(gutter.column, along, want),
        };
        if changed {
            // A drag changes the layout like any gesture: a pending restore is given up and the new sizes are saved (debounced).
            self.touch_layout(cx);
            self.save_layout(cx);
            cx.notify();
        }
    }

    /// One focus handle per slot, so focus inside a slot (a click on a field, Tab) makes it active.
    fn sync_slot_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<SlotId> = self.grid.slots().iter().map(|s| s.id).collect();
        self.slot_focus.retain(|id, _| ids.contains(id));
        for id in ids {
            if self.slot_focus.contains_key(&id) {
                continue;
            }
            let handle = cx.focus_handle();
            let subscription = cx.on_focus_in(&handle, window, move |this, _, cx| this.focus_slot(id, cx));
            self.slot_focus.insert(id, crate::frame::SlotFocus { handle, _subscription: subscription });
        }
    }
}

#[cfg(test)]
#[path = "grid_view_tests.rs"]
mod tests;
