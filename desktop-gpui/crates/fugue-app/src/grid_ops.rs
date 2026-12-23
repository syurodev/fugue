//! The frame's grid operations: what a header action, a menu item, a gutter, a key or the rail asks of the model.
//! Every one is a no-op behind the vault gate (no layout changes while the app is locked), and redraws only
//! when the model changed.

use fugue_store::{Direction, Preset, SlotId, SlotKind, Split};
use gpui::{Context, Window};

use crate::frame::AppFrame;
use crate::grid_ease::{newly_placed, places};

impl AppFrame {
    /// Returns the new slot, so a split made with the pointer can fade it in.
    pub(crate) fn split_slot(&mut self, id: SlotId, split: Split, cx: &mut Context<Self>) -> Option<SlotId> {
        let new = (!self.gated(cx)).then(|| self.grid.split(id, split)).flatten()?;
        self.grid_changed(cx);
        Some(new)
    }

    pub(crate) fn toggle_maximize(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.toggle_maximize(id) {
            self.grid_changed(cx);
        }
    }

    /// Returns the slot that moved.
    pub(crate) fn move_slot(&mut self, id: SlotId, direction: Direction, cx: &mut Context<Self>) -> Option<SlotId> {
        let moved = !self.gated(cx) && self.grid.move_slot(id, direction);
        moved.then(|| {
            self.grid_changed(cx);
            id
        })
    }

    pub(crate) fn make_main(&mut self, id: SlotId, cx: &mut Context<Self>) -> Option<SlotId> {
        let moved = !self.gated(cx) && self.grid.make_main(id);
        moved.then(|| {
            self.grid_changed(cx);
            id
        })
    }

    pub(crate) fn close_slot(&mut self, id: SlotId, cx: &mut Context<Self>) {
        if !self.gated(cx) && self.grid.close(id) {
            self.grid_changed(cx);
        }
    }

    /// Returns the slots the preset put somewhere new.
    pub(crate) fn apply_preset(&mut self, preset: Preset, cx: &mut Context<Self>) -> Vec<SlotId> {
        if self.gated(cx) {
            return Vec::new();
        }
        let before = places(&self.grid);
        self.grid.apply_preset(preset);
        let after = places(&self.grid);
        self.grid_changed(cx);
        newly_placed(&before, &after)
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
            SlotKind::Session | SlotKind::Inbox | SlotKind::Accounts | SlotKind::Vault | SlotKind::Subagents | SlotKind::Empty => None,
        };
        if let Some(handle) = primary.or_else(|| self.slot_focus.get(&active).map(|f| f.handle.clone())) {
            handle.focus(window, cx);
        }
    }
}
