//! Dragging a slot by its header onto another slot (FUG-434): the drag payload and its chip, the hover that turns
//! the pointer into a drop zone, the highlight that shows where the slot will go, the drop and Escape.
//! The rule (zones, limits, weights) is `fugue_store::GridModel::drop_slot`; this file only feeds it a pointer.

use fugue_store::{DropZone, SlotId};
use gpui::prelude::*;
use gpui::{div, px, relative, Bounds, Context, Div, FontWeight, Pixels, Point, Render, SharedString, Window};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{lucide, Tokens, CONTROL_H_COMPACT, ICON_SM, RADIUS_CONTROL, RADIUS_ISLAND, TEXT_SM};

use crate::frame::AppFrame;

/// The inset of the highlight from its slot's island: the grid's gap, so it never touches a neighbour.
const INSET: f32 = 4.0;

/// How far the chip sits from the pointer.
const CHIP_OFFSET: f32 = 14.0;

/// What a slot's header drags: which slot, and what its chip shows.
#[derive(Clone)]
pub(crate) struct SlotDrag {
    pub(crate) id: SlotId,
    pub(crate) icon: Lucide,
    pub(crate) title: SharedString,
}

/// The chip that follows the pointer: the slot's icon and title on a control-sized surface.
pub(crate) struct SlotGhost {
    icon: Lucide,
    title: SharedString,
    /// Where in the header the drag was grabbed: GPUI keeps that spot under the pointer, so the chip is moved back.
    grab: Point<Pixels>,
}

impl SlotGhost {
    pub(crate) fn new(drag: &SlotDrag, grab: Point<Pixels>) -> Self {
        Self { icon: drag.icon, title: drag.title.clone(), grab }
    }
}

impl Render for SlotGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let chip = h_flex()
            .h(px(CONTROL_H_COMPACT))
            .px_3()
            .gap_2()
            .items_center()
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(t.row_cursor())
            .bg(t.canvas_bg)
            .shadow_md()
            .child(lucide(self.icon, ICON_SM, cx))
            .child(div().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(t.fg).child(self.title.clone()));
        // The chip sits just below and right of the pointer, so it never hides the zone under it.
        div().pl(self.grab.x + px(CHIP_OFFSET)).pt(self.grab.y + px(CHIP_OFFSET)).child(chip)
    }
}

impl AppFrame {
    /// The pointer moved over `target` (whose island is `bounds`) while `dragged` is carried: the zone under it,
    /// or none when the model refuses that drop, so a refused drop shows no highlight.
    pub(crate) fn drag_over(
        &mut self,
        dragged: SlotId,
        target: SlotId,
        bounds: Bounds<Pixels>,
        pointer: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let hover = if bounds.contains(&pointer) && !self.gated(cx) {
            let fx = f32::from(pointer.x - bounds.origin.x) / f32::from(bounds.size.width).max(1.0);
            let fy = f32::from(pointer.y - bounds.origin.y) / f32::from(bounds.size.height).max(1.0);
            DropZone::at(fx, fy).filter(|zone| self.grid.can_drop(dragged, target, *zone)).map(|zone| (target, zone))
        } else if self.slot_drop.is_some_and(|(at, _)| at == target) {
            None
        } else {
            return;
        };
        if hover != self.slot_drop {
            self.slot_drop = hover;
            cx.notify();
        }
    }

    /// The drag ended on `target`: drop where the highlight was, if it was on this slot.
    pub(crate) fn drop_on(&mut self, dragged: SlotId, target: SlotId, cx: &mut Context<Self>) {
        let hover = self.slot_drop.take().filter(|(at, _)| *at == target);
        if let Some((_, zone)) = hover {
            if !self.gated(cx) && self.grid.drop_slot(dragged, target, zone) {
                self.focus_request = true;
            }
        }
        cx.notify();
    }

    /// Escape: put the slot back (drop nowhere). Any other time the key goes on to whoever wanted it.
    pub(crate) fn cancel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cx.has_active_drag() {
            cx.stop_active_drag(window);
            self.slot_drop = None;
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    /// The tinted area over the part of `slot` the dragged slot would take, while a slot drag is on.
    pub(crate) fn drop_highlight(&self, slot: SlotId, cx: &Context<Self>) -> Option<Div> {
        let (_, zone) = self.slot_drop.filter(|(at, _)| *at == slot)?;
        if !cx.has_active_drag() {
            return None;
        }
        let t = Tokens::of(cx);
        let area =
            div().absolute().rounded(px(RADIUS_ISLAND - INSET)).border_2().border_color(t.row_cursor()).bg(t.status_info.opacity(0.16));
        let area = match zone {
            DropZone::Center => area.size_full(),
            DropZone::Left => area.top_0().bottom_0().left_0().w(relative(0.5)),
            DropZone::Right => area.top_0().bottom_0().right_0().w(relative(0.5)),
            DropZone::Top => area.left_0().right_0().top_0().h(relative(0.5)),
            DropZone::Bottom => area.left_0().right_0().bottom_0().h(relative(0.5)),
        };
        Some(div().absolute().inset_0().p(px(INSET)).child(div().relative().size_full().child(area)))
    }
}
