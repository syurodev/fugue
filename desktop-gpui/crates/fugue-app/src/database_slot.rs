//! The window's Database slot: it is told whether it is on screen, whether the app is locked and which workspace it
//! was opened from (FUG-530).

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
        let workspace = self.database_workspace(cx);
        // A slot with no stored workspace, or one deleted since, holds what it shows (none until the host listed
        // them). While the session that says where the person is has no place yet, the one shown is a stand-in and is
        // not held.
        let tree = self.store.read(cx).tree();
        let held = self.grid.database_workspace().is_some_and(|id| tree.workspaces().iter().any(|ws| ws.id == id));
        let unplaced = self.person_session().is_some_and(|session| self.session_workspace(session, cx).is_none());
        if let Some((id, _)) = workspace.as_ref().filter(|_| open && !held && !unplaced) {
            self.grid.set_database_workspace(id);
            // This pass saved the layout before the modules were synced. Nothing is written when it did not change.
            self.save_layout(cx);
        }
        self.database.update(cx, |slot, cx| slot.sync(open, locked, workspace, cx));
    }

    /// The workspace the slot was opened from, while the tree has it; else the active session's, else the one in view.
    fn database_workspace(&self, cx: &Context<Self>) -> Option<(String, String)> {
        let tree = self.store.read(cx).tree();
        let listed = |id: &str| tree.workspaces().iter().find(|ws| ws.id == id);
        let own = || self.person_session().and_then(|session| self.session_workspace(session, cx));
        let found = self.grid.database_workspace().and_then(listed).or_else(|| own().and_then(|id| listed(&id)));
        found.map(|ws| (ws.id.clone(), ws.name.clone())).or_else(|| self.vault_workspace(cx))
    }

    /// The session that says where the person is: the active slot's, else the one focused last, shown or left.
    fn person_session(&self) -> Option<&str> {
        self.grid.active_session().or_else(|| self.grid.recent_session())
    }

    /// A session's workspace, when it is one the host lists. The open pane knows it while the sidebar's filter
    /// hides the session; the sidebar is asked too, as a pane may name one that is not listed (the demo's do).
    fn session_workspace(&self, session: &str, cx: &Context<Self>) -> Option<String> {
        let tree = self.store.read(cx).tree();
        let listed = |id: &String| !id.is_empty() && tree.workspaces().iter().any(|ws| ws.id == *id);
        let placed = self.session_place(session, cx).map(|(workspace, _)| workspace).filter(listed);
        placed.or_else(|| tree.find_session(session).map(|(workspace, _)| workspace.id.clone()).filter(listed))
    }

    /// The workspace the person is in as they ask for Database, read before the grid changes: that of the active
    /// slot's draft or session, else of the session focused last. None from inside the slot, which keeps its own.
    pub(crate) fn database_origin(&self, cx: &Context<Self>) -> Option<String> {
        if self.grid.active_kind() == SlotKind::Database {
            return None;
        }
        let draft = self.window_state.read(cx).draft().filter(|_| self.draft_slot == Some(self.grid.active()));
        if let Some(workspace) = draft {
            return Some(workspace.to_owned());
        }
        self.session_workspace(self.person_session()?, cx)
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
