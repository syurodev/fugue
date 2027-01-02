//! The window's Database slot and the tree of connections in its sidebar (FUG-529, FUG-530). Both are told which
//! workspace they are for, whether they are on screen and whether the app is locked; what one asks of the other
//! passes through here.

use fugue_module_database::{DatabaseSlot, DatabaseTree, SlotEvent, TreeEvent, TreeTarget};
use fugue_store::{DbNodeKey, Opened, SessionStore, SlotKind};
use gpui::prelude::*;
use gpui::{Context, Entity, Window};

use crate::frame::AppFrame;
use crate::modules::Section;

pub(crate) fn create(
    store: &Entity<SessionStore>,
    window: &mut Window,
    cx: &mut Context<AppFrame>,
) -> (Entity<DatabaseSlot>, Entity<DatabaseTree>) {
    let database = store.read(cx).database().clone();
    let slot = cx.new(|cx| DatabaseSlot::new(database.clone(), cx));
    let tree = cx.new(|cx| DatabaseTree::new(database, window, cx));
    cx.subscribe_in(&tree, window, |this, _, event: &TreeEvent, window, cx| this.tree_asked(event, window, cx)).detach();
    cx.subscribe_in(&slot, window, |this, _, event: &SlotEvent, window, cx| this.slot_told(event, window, cx)).detach();
    // The row of the connection whose form is open is marked.
    cx.observe(&slot, |this, slot, cx| {
        let open = slot.read(cx).open_connection(cx);
        this.database_tree.update(cx, |tree, cx| tree.set_marked(open, cx));
    })
    .detach();
    (slot, tree)
}

impl AppFrame {
    /// The modules that follow the grid and the app's lock.
    pub(crate) fn sync_modules(&mut self, cx: &mut Context<Self>) {
        self.sync_code(cx);
        self.sync_database(cx);
        self.sync_agent(cx);
    }

    /// The step a module takes when its slot is opened, by a press or for an agent: the one list of them.
    /// `workspace` is the one the slot is to show; `None` leaves that to the module. With `read` false nothing is read
    /// that reaches another machine or opens an item anew. A module may still read its own list from the Fugue host,
    /// and restore from it what the user already had open: the Code slot reads the user's own active tab either way.
    pub(crate) fn slot_opened(
        &mut self,
        kind: SlotKind,
        workspace: Option<String>,
        focus: Option<String>,
        read: bool,
        cx: &mut Context<Self>,
    ) {
        match kind {
            SlotKind::Accounts if read => self.accounts.update(cx, |view, cx| view.opened(cx)),
            SlotKind::Inbox if read => self.inbox.update(cx, |view, cx| view.opened(focus, cx)),
            SlotKind::Vault => self.vault_opened(workspace.as_deref(), read, cx),
            SlotKind::Code => {
                // The line of the tab being left is kept before another takes its place.
                self.sync_code(cx);
                match workspace {
                    Some(id) => self.grid.code_mut().show(&id),
                    None => self.code_opened(cx),
                }
                self.sync_code(cx);
            }
            SlotKind::Database => self.database_opened(workspace, read, cx),
            _ => {}
        }
    }

    /// The workspace a slot made for a request starts on, set before the module first looks, so that it reads no
    /// other one's list.
    pub(crate) fn aim_for_agent(&mut self, kind: SlotKind, workspace_id: Option<&str>, cx: &Context<Self>) {
        let listed = |id: &&str| self.store.read(cx).tree().workspaces().iter().any(|ws| ws.id == *id);
        if let (SlotKind::Database, Some(id)) = (kind, workspace_id.filter(listed)) {
            self.grid.set_database_workspace(id);
        }
    }

    /// New, Edit or Duplicate from the sidebar: the slot comes forward, and opened if it is not there.
    pub(crate) fn tree_asked(&mut self, event: &TreeEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The slot that opens for it moves in as it does from the rail.
        let mut there = false;
        self.travel_press(window, cx, |this, cx| there = this.database_forward(cx));
        if !there {
            return;
        }
        self.database.update(cx, |slot, cx| match event {
            TreeEvent::New => slot.new_connection(window, cx),
            TreeEvent::Edit(id) => slot.edit_connection(id.clone(), window, cx),
            TreeEvent::Duplicate(id) => slot.duplicate_connection(id.clone(), window, cx),
            TreeEvent::OpenTable(target) => slot.open_table(target.clone(), window, cx),
        });
    }

    /// Opens or focuses the slot for the workspace the sidebar shows. Unlike a press of the rail item, this does not
    /// take the workspace of the session the person comes from.
    fn database_forward(&mut self, cx: &mut Context<Self>) -> bool {
        if self.gated(cx) {
            return false;
        }
        if let Some((id, _)) = self.database_workspace(cx) {
            self.grid.set_database_workspace(&id);
        }
        if self.grid.open_kind(self.grid.active(), SlotKind::Database) == Opened::Refused {
            return false;
        }
        self.database_opened(None, true, cx);
        self.grid_changed(cx);
        true
    }

    fn slot_told(&mut self, event: &SlotEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SlotEvent::ShowConnections => self.travel_press(window, cx, |this, cx| {
                this.set_section(Section::Database, cx);
                if !this.sidebar_open {
                    this.toggle_sidebar(cx);
                }
                this.sync_modules(cx);
                cx.notify();
            }),
            SlotEvent::Saved { workspace, id } => {
                let target = TreeTarget::Node(DbNodeKey::Connection { id: id.clone() });
                self.database_tree.update(cx, |tree, cx| {
                    if tree.workspace_id() == workspace {
                        tree.reveal(target, window, cx);
                    }
                });
            }
        }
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
        // One workspace for the slot and for the tree beside it. While the host has listed none, before the first
        // answer or when it is lost, both keep the last one; a host that lists no workspace leaves both with none.
        let unlisted = !self.store.read(cx).tree().listed();
        let workspace = workspace.or_else(|| self.database.read(cx).workspace().filter(|_| unlisted));
        let listed = self.sidebar_open && self.section == Section::Database;
        self.database.update(cx, |slot, cx| slot.sync(open, listed, locked, workspace.clone(), cx));
        self.database_tree.update(cx, |tree, cx| tree.sync(listed, locked, workspace, cx));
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
    pub(crate) fn person_session(&self) -> Option<&str> {
        self.grid.active_session().or_else(|| self.grid.recent_session())
    }

    /// A session's workspace, when it is one the host lists. The open pane knows it while the sidebar's filter
    /// hides the session; the sidebar is asked too, as a pane may name one that is not listed (the demo's do).
    pub(crate) fn session_workspace(&self, session: &str, cx: &Context<Self>) -> Option<String> {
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

    /// While `on`, what a module reads is for a request, not for the user: the list that is read then folds the open
    /// nodes of a changed connection instead of asking its server again.
    pub(crate) fn quiet_modules(&mut self, on: bool, cx: &mut Context<Self>) {
        let database = self.store.read(cx).database().clone();
        database.update(cx, |store, _| store.set_quiet(on));
    }

    /// Opened, `from` a workspace when one says which: the list is read again.
    pub(crate) fn database_opened(&mut self, from: Option<String>, read: bool, cx: &mut Context<Self>) {
        if let Some(workspace) = from {
            self.grid.set_database_workspace(&workspace);
        }
        self.sync_database(cx);
        if read {
            self.database.update(cx, |slot, cx| slot.opened(cx));
        }
    }
}

#[cfg(test)]
#[path = "database_slot_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "database_sidebar_tests.rs"]
mod sidebar_tests;

#[cfg(test)]
#[path = "database_review_tests.rs"]
mod review_tests;

#[cfg(test)]
#[path = "database_deferred_tests.rs"]
mod deferred_tests;

#[cfg(test)]
#[path = "database_agent_tests.rs"]
mod agent_tests;

#[cfg(test)]
#[path = "database_table_view_tests.rs"]
mod table_view_tests;
