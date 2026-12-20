//! The frame's side of the saved layout (FUG-436): restore the stored slot layout once after the link is up, and tell the
//! layout store what the grid is so it can save it. The rules (what is read, written, retried) are in `fugue-store`.
//!
//! Restore waits for the vault gate to open, like every other grid operation, and is skipped when the user changed the grid
//! before the stored layout was read (their layout is saved instead). A restored session the host no longer lists is left
//! to the reap in `sync_sessions`, which is the one place that clears a gone session from its slot.

use fugue_module_settings::Pane;
use fugue_store::LayoutEvent;
use gpui::Context;

use crate::frame::AppFrame;

impl AppFrame {
    /// Restores when the store says a stored layout is ready.
    pub(crate) fn watch_layout(&mut self, cx: &mut Context<Self>) {
        cx.subscribe(&self.layout.clone(), |this, _, _: &LayoutEvent, cx| {
            this.try_restore(cx);
            this.sync_sessions(cx);
            cx.notify();
        })
        .detach();
    }

    /// A gesture changed the grid: a restore that has not happened is given up. Called by `grid_changed`, before the save.
    pub(crate) fn touch_layout(&mut self, cx: &mut Context<Self>) {
        self.layout.update(cx, |layout, _| layout.touch());
    }

    /// Tells the layout store what the grid is now; it saves after its debounce when that differs from what the host holds.
    pub(crate) fn save_layout(&mut self, cx: &mut Context<Self>) {
        let grid = &self.grid;
        self.layout.update(cx, |layout, cx| layout.changed(grid, cx));
    }

    /// Takes the stored layout, once, when it is ready and the vault gate is open.
    pub(crate) fn try_restore(&mut self, cx: &mut Context<Self>) {
        if self.gated(cx) || !self.layout.read(cx).restore_ready() {
            return;
        }
        if let Some(restored) = self.layout.update(cx, |layout, _| layout.take_restore()) {
            self.grid = restored.grid;
            // The restored layout says which session each slot shows; the first-session shortcut must not replace one.
            self.first_adopted = true;
            self.slot_focus.retain(|id, _| self.grid.slot(*id).is_some());
            self.draft_slot = None;
            if let Some(pane) = restored.settings_pane.as_deref().and_then(Pane::from_key) {
                fugue_module_settings::remember(pane, cx);
            }
            self.focus_request = false;
        }
        // The grid as it is now is what the host holds (or, with nothing to restore, what the default is): not written back.
        let grid = &self.grid;
        self.layout.update(cx, |layout, _| layout.restored(grid));
    }
}
