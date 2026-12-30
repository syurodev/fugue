//! The frame's side of the saved layout (FUG-436): restore the stored slot layout once after the link is up, and tell the
//! layout store what the grid is so it can save it. The rules (what is read, written, retried) are in `fugue-store`.
//!
//! Restore waits for the vault gate to open, like every other grid operation, and is skipped when the user changed the grid
//! before the stored layout was read (their layout is saved instead). A restored session the host no longer lists is
//! reaped by `sync_sessions`, the one place that clears a gone session from its slot: the restore tells the store the
//! sessions are expected to be listed, so a complete listing without one counts as a miss although it was never seen.

use fugue_module_settings::Pane;
use fugue_store::LayoutEvent;
use gpui::Context;

use crate::frame::AppFrame;

impl AppFrame {
    /// Restores when the store says a stored layout is ready.
    pub(crate) fn watch_layout(&mut self, cx: &mut Context<Self>) {
        cx.subscribe(&self.layout.clone(), |this, _, _: &LayoutEvent, cx| {
            this.try_restore(cx);
            this.forget_deleted_workspaces(cx);
            this.sync_sessions(cx);
            cx.notify();
        })
        .detach();
        self.flush_layout_on_exit(cx);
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

    /// The open files of a workspace the host no longer lists go; a list not read on this connection says nothing.
    pub(crate) fn forget_deleted_workspaces(&mut self, cx: &mut Context<Self>) {
        let listed = self.store.read(cx).tree().complete_list().map(|ids| ids.into_iter().map(str::to_owned).collect::<Vec<_>>());
        let Some(listed) = listed else { return };
        let known: Vec<&str> = listed.iter().map(String::as_str).collect();
        if self.grid.code_mut().retain_workspaces(&known) {
            self.grid_changed(cx);
        }
    }

    /// Takes the stored layout, once, when it is ready and the vault gate is open.
    pub(crate) fn try_restore(&mut self, cx: &mut Context<Self>) {
        if self.gated(cx) || !self.layout.read(cx).restore_ready() {
            return;
        }
        let restored = self.layout.update(cx, |layout, _| layout.take_restore());
        let mut applied = false;
        let mut declined = false;
        if let Some(restored) = restored {
            // The width is the window's own, so it holds even when the slots are refused below.
            self.sidebar_chosen = restored.sidebar_width.or(self.sidebar_chosen);
            // The store decides first whether the whole app can follow these sessions: a layout it refuses (the cap is for every
            // window together) is not applied, the window keeps its default grid and says so, and the stored record is left alone.
            let mut shown = restored.grid.shown_sessions();
            shown.sort();
            let key = self.window_state.read(cx).key();
            if self.store.update(cx, |store, cx| store.show_sessions(key, &shown, cx)).is_ok() {
                self.grid = restored.grid;
                self.shown_pushed = shown;
                self.grid_accepted = self.grid.clone();
                // The restored layout says which session each slot shows; the first-session shortcut must not replace one.
                self.first_adopted = true;
                let restored_sessions = self.grid.shown_sessions();
                self.store.update(cx, |store, _| store.expect_sessions_listed(&restored_sessions));
                self.slot_focus.retain(|id, _| self.grid.slot(*id).is_some());
                self.draft_slot = None;
                if let Some(pane) = restored.settings_pane.as_deref().and_then(Pane::from_key) {
                    fugue_module_settings::remember(pane, cx);
                }
                self.focus_request = false;
                applied = true;
            } else {
                // The window keeps its default grid: the first-session shortcut must not fill it, or the first tree update would
                // write that grid over the stored layout without a gesture.
                self.first_adopted = true;
                declined = true;
            }
        }
        // The layout store compares the grid with what the host holds: a restored grid is not written back; a default grid
        // over a document that could not be read (with a session the app adopted meanwhile) is saved; a declined restore
        // writes nothing until the user changes this window's layout.
        let grid = &self.grid;
        self.layout.update(cx, |layout, cx| if declined { layout.declined(grid) } else { layout.restored(grid, applied, cx) });
    }

    /// Sends a waiting layout write once when the app quits or this window closes, without waiting for its answer.
    pub(crate) fn flush_layout_on_exit(&mut self, cx: &mut Context<Self>) {
        // The quit hook lives as long as the app, so it holds the store weakly: a closed window's store is freed with it.
        let layout = self.layout.downgrade();
        cx.on_app_quit(move |_, cx| {
            layout.update(cx, |layout, cx| layout.flush(cx)).ok();
            async {}
        })
        .detach();
        let layout = self.layout.downgrade();
        cx.on_release(move |_, cx| {
            layout.update(cx, |layout, cx| layout.flush(cx)).ok();
        })
        .detach();
    }
}
