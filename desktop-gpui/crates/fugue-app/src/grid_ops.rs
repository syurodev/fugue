//! The frame's grid operations: what a header action, a menu item, a gutter, a key or the rail asks of the model.
//! Every one is a no-op behind the vault gate (no layout changes while the app is locked), and redraws only
//! when the model changed.

use fugue_store::{Direction, GridModel, Preset, SlotId, SlotKind, Split};
use gpui::{App, Context, Window};
use gpui_component::WindowExt as _;

use crate::frame::AppFrame;

impl AppFrame {
    pub(crate) fn split_slot(&mut self, id: SlotId, split: Split, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.split(id, split).is_some() {
            self.grid_changed(cx);
        }
    }

    pub(crate) fn toggle_maximize(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.toggle_maximize(id) {
            self.grid_changed(cx);
        }
    }

    pub(crate) fn move_slot(&mut self, id: SlotId, direction: Direction, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.move_slot(id, direction) {
            self.grid_changed(cx);
        }
    }

    pub(crate) fn make_main(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.make_main(id) {
            self.grid_changed(cx);
        }
    }

    pub(crate) fn close_slot(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.close(id) {
            self.grid_changed(cx);
        }
    }

    pub(crate) fn apply_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        if !self.gated(cx) {
            self.grid.apply_preset(preset);
            self.grid_changed(cx);
        }
    }

    /// Makes `id` the active slot: a click or focus inside it.
    pub(crate) fn focus_slot(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.active() != id && self.grid.focus(id) {
            self.grid_changed(cx);
        }
    }

    /// The keys: focus the slot at `index` in reading order; the next frame moves the window's focus into it.
    pub(crate) fn focus_nth(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        if let Some(slot) = self.grid.slots().get(index).copied() {
            self.grid.focus(slot.id);
            self.focus_request = true;
            self.grid_changed(cx);
        }
    }

    /// Moves the window's focus into the active slot: its module's main field when it has one (the Session's
    /// composer), else the slot itself, so the keys keep working from there.
    pub(crate) fn focus_active_slot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.grid.active();
        let primary = match self.grid.active_kind() {
            SlotKind::Session if !self.link_screen_shown(cx) => {
                self.slot_composer(active).map(|composer| composer.read(cx).input_focus(cx))
            }
            SlotKind::Code => self.code.read(cx).focus_target(cx),
            _ => None,
        };
        if let Some(handle) = primary.or_else(|| self.slot_focus.get(&active).map(|f| f.handle.clone())) {
            handle.focus(window, cx);
        }
    }

    /// What had the keyboard is not drawn any more (its slot closed or was cut by a preset, or the host dropped its
    /// session), so no key would reach the grid: the active slot takes it. A field that is still drawn loses nothing.
    pub(crate) fn recover_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // After this frame, which GPUI does not redraw for focus moved while it tells of the loss. By then a dialog or
        // sheet has taken the keyboard back for itself, and the vault gate may be up: neither is overridden.
        cx.defer_in(window, |this, window, cx| {
            if !this.gated(cx) && !window.has_active_dialog(cx) && !window.has_active_sheet(cx) {
                this.focus_active_slot(window, cx);
            }
        });
    }

    pub(crate) fn slot_holds_focus(&self, id: SlotId, window: &Window, cx: &App) -> bool {
        self.slot_focus.get(&id).is_some_and(|focus| focus.handle.contains_focused(window, cx))
    }
}

/// Whether the slot that holds the focus, as `holds_focus` tells, is behind the maximized one. Keys pressed there would
/// reach nothing, not even the one that restores the grid.
pub(crate) fn hides(grid: &GridModel, holds_focus: impl Fn(SlotId) -> bool) -> bool {
    grid.maximized().is_some_and(|front| grid.slots().iter().any(|slot| slot.id != front && holds_focus(slot.id)))
}

#[cfg(test)]
#[path = "grid_ops_tests.rs"]
mod tests;
