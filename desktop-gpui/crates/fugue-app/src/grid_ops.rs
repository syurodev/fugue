//! The frame's grid operations: what a header action, a menu item, a gutter, a key or the rail asks of the model.
//! Every one is a no-op behind the vault gate (no layout changes while the app is locked), and redraws only
//! when the model changed.

use fugue_store::{Direction, Preset, SlotId, Split};
use gpui::{Context, Window};

use crate::frame::AppFrame;

impl AppFrame {
    pub(crate) fn split_slot(&mut self, id: SlotId, split: Split, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.split(id, split).is_some() {
            cx.notify();
        }
    }

    pub(crate) fn toggle_maximize(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.toggle_maximize(id) {
            cx.notify();
        }
    }

    pub(crate) fn move_slot(&mut self, id: SlotId, direction: Direction, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.move_slot(id, direction) {
            cx.notify();
        }
    }

    pub(crate) fn make_main(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.make_main(id) {
            cx.notify();
        }
    }

    pub(crate) fn close_slot(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.close(id) {
            cx.notify();
        }
    }

    pub(crate) fn apply_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        if !self.gated(cx) {
            self.grid.apply_preset(preset);
            cx.notify();
        }
    }

    /// Makes `id` the active slot: a click or focus inside it.
    pub(crate) fn focus_slot(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.active() != id && self.grid.focus(id) {
            cx.notify();
        }
    }

    /// The keys: focus the slot at `index` in reading order, and move the window's focus into it.
    pub(crate) fn focus_nth(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        if let Some(slot) = self.grid.slots().get(index).copied() {
            self.grid.focus(slot.id);
            if let Some(focus) = self.slot_focus.get(&slot.id) {
                focus.handle.focus(window, cx);
            }
            cx.notify();
        }
    }
}
