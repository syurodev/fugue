//! The window's Database slot: it is told whether it is on screen, whether the app is locked and which workspace is
//! in view (FUG-530).

use fugue_module_database::DatabaseSlot;
use fugue_store::{SessionStore, SlotKind};
use gpui::prelude::*;
use gpui::{Context, Entity};

use crate::frame::AppFrame;

pub(crate) fn create(store: &Entity<SessionStore>, cx: &mut Context<AppFrame>) -> Entity<DatabaseSlot> {
    let database = store.read(cx).database().clone();
    cx.new(|cx| DatabaseSlot::new(database, cx))
}

impl AppFrame {
    /// The modules that follow the grid and the app's lock.
    pub(crate) fn sync_modules(&mut self, cx: &mut Context<Self>) {
        self.sync_code(cx);
        self.sync_database(cx);
    }

    fn sync_database(&mut self, cx: &mut Context<Self>) {
        // Behind the vault gate nothing is read.
        let (locked, open) = (self.gated(cx), self.grid.is_open(SlotKind::Database));
        let workspace = self.vault_workspace(cx);
        self.database.update(cx, |slot, cx| slot.sync(open, locked, workspace, cx));
    }

    /// Opened from the rail or the palette: the list is read again, for the workspace in view.
    pub(crate) fn database_opened(&mut self, cx: &mut Context<Self>) {
        self.sync_database(cx);
        self.database.update(cx, |slot, cx| slot.opened(cx));
    }
}
