//! The window's Database slot: it is told whether it is on screen, whether the app is locked and which workspace it
//! was opened from (FUG-530).

use fugue_module_database::DatabaseSlot;
use fugue_store::{SessionStore, SlotKind};
use gpui::prelude::*;
use gpui::{App, Context, Entity};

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
        let workspace = self.database_workspace(cx);
        // A slot from a layout with none stored holds what it first shows.
        if let Some((id, _)) = workspace.as_ref().filter(|_| open && self.grid.database_workspace().is_none()) {
            self.grid.set_database_workspace(id);
        }
        self.database.update(cx, |slot, cx| slot.sync(open, locked, workspace, cx));
    }

    /// The workspace the slot was opened from, while the tree has it; else the one in view.
    fn database_workspace(&self, cx: &App) -> Option<(String, String)> {
        let tree = self.store.read(cx).tree();
        let held = self.grid.database_workspace().and_then(|id| tree.workspaces().iter().find(|ws| ws.id == id));
        held.map(|ws| (ws.id.clone(), ws.name.clone())).or_else(|| self.vault_workspace(cx))
    }

    /// The workspace the person is in as they ask for Database, read before the grid changes: that of the active
    /// slot's draft or session, else of the session focused last. None from inside the slot, which keeps its own.
    pub(crate) fn database_origin(&self, cx: &App) -> Option<String> {
        if self.grid.active_kind() == SlotKind::Database {
            return None;
        }
        let draft = self.window_state.read(cx).draft().filter(|_| self.draft_slot == Some(self.grid.active()));
        if let Some(workspace) = draft {
            return Some(workspace.to_owned());
        }
        let session = self.grid.active_session().or_else(|| self.grid.recent_session())?;
        self.store.read(cx).tree().find_session(session).map(|(ws, _)| ws.id.clone()).filter(|id| !id.is_empty())
    }

    /// Opened from the rail or the palette, `from` a workspace: the list is read again.
    pub(crate) fn database_opened(&mut self, from: Option<String>, cx: &mut Context<Self>) {
        if let Some(workspace) = from {
            self.grid.set_database_workspace(&workspace);
        }
        self.sync_database(cx);
        self.database.update(cx, |slot, cx| slot.opened(cx));
    }
}

#[cfg(test)]
#[path = "database_slot_tests.rs"]
mod tests;
