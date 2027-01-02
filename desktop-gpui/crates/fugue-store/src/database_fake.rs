//! A host played by a test (FUG-529): the views of the Database state are driven with what a host would have
//! answered, with no link and no wire type in the test. Compiled only with the `test-support` feature.

use fugue_hostlink::{DatabaseCommand, DatabaseUpdate, DbConnection, DbListing, DbNodeContent, DbSshChoice, RpcFailure};
use gpui::Context;

use crate::database::DatabaseStore;
use crate::database_errors::{failure, DbOp};
use crate::database_model::DatabaseState;
use crate::database_read::{DbNodeKey, DbStatus};

impl DatabaseState {
    /// The list of a workspace is read and answered, as a host's answer is taken: what it no longer lists is gone,
    /// and a connection that changed drops what was read under it.
    pub fn fake_list(&mut self, workspace_id: &str, connections: Vec<DbConnection>) {
        self.asked(workspace_id);
        let ticket = self.next_ticket();
        self.workspace(workspace_id).list.begin(ticket);
        let listing = DbListing { connections, details_withheld: false };
        self.apply(DatabaseUpdate::Listed { ticket, result: Ok(listing) });
    }

    /// The list of a workspace is being read.
    pub fn fake_listing(&mut self, workspace_id: &str) {
        let ticket = self.next_ticket();
        self.workspace(workspace_id).list.begin(ticket);
    }

    /// The read of a list was refused with this code.
    pub fn fake_list_failed(&mut self, workspace_id: &str, code: &str) {
        self.asked(workspace_id);
        self.workspace(workspace_id).list.fail(failure(code, DbOp::Read));
    }

    /// The SSH configurations of a workspace, or the code their read was refused with.
    pub fn fake_ssh(&mut self, workspace_id: &str, result: Result<Vec<DbSshChoice>, &str>) {
        self.asked(workspace_id);
        let ssh = &mut self.workspace(workspace_id).ssh;
        match result {
            Ok(choices) => ssh.set(choices),
            Err(code) => ssh.fail(failure(code, DbOp::Read)),
        }
    }

    /// What the read of a node brought, or the code it was refused with.
    pub fn fake_node(&mut self, workspace_id: &str, key: &DbNodeKey, result: Result<DbNodeContent, &str>) {
        let node = self.workspace(workspace_id).nodes.entry(key.clone()).or_default();
        match result {
            Ok(content) => node.set(content),
            Err(code) => node.fail(failure(code, DbOp::Read)),
        }
    }

    /// A read of a node is on its way.
    pub fn fake_reading(&mut self, workspace_id: &str, key: &DbNodeKey) {
        let ticket = self.next_ticket();
        self.workspace(workspace_id).nodes.entry(key.clone()).or_default().begin(ticket);
    }

    /// Marks a node open, with no read.
    pub fn fake_open(&mut self, workspace_id: &str, key: &DbNodeKey) {
        self.workspace(workspace_id).open.insert(key.clone());
    }

    /// A connection was deleted by someone else.
    pub fn fake_deleted(&mut self, workspace_id: &str, id: &str) {
        self.forget(workspace_id, id);
    }

    /// The host is back after it was lost: the lists are read again and the views are told.
    pub fn fake_reconnect(&mut self) {
        self.reconnected();
    }

    /// The vault locked: names only.
    pub fn fake_lock(&mut self) {
        self.set_vault_locked(true);
        self.commands.clear();
        for workspace in self.workspaces.values_mut() {
            if workspace.list.status == DbStatus::Loading {
                workspace.list.status = DbStatus::Loaded;
            }
        }
    }
}

impl DatabaseStore {
    /// From here on the test is the host: nothing is sent, and what was asked waits for the test's answer.
    pub fn fake_host(&mut self) {
        self.held = true;
    }

    /// From here on nothing can be sent, as with a host that is gone before the app is told: every command fails
    /// in the call that made it.
    pub fn fake_unreachable(&mut self) {
        (self.held, self.host) = (false, None);
    }

    /// What the store asked of the host since the last call.
    pub fn fake_sent(&mut self) -> Vec<DatabaseCommand> {
        std::mem::take(&mut self.sent)
    }

    /// Changes the state as a host's answers would have, and tells the views.
    pub fn fake(&mut self, change: impl FnOnce(&mut DatabaseState), cx: &mut Context<Self>) {
        self.run(cx, change);
    }

    /// Answers the write that is under way: the record of a save or a copy, nothing for the others. False when
    /// none runs.
    pub fn fake_written(&mut self, result: Result<Option<DbConnection>, &str>, cx: &mut Context<Self>) -> bool {
        let Some(ticket) = self.state().busy().map(|write| write.ticket) else { return false };
        let result = result.map(|record| record.map(Box::new)).map_err(|code| RpcFailure { code: code.to_owned() });
        self.run(cx, |state| state.apply(DatabaseUpdate::Written { ticket, result }))
    }

    /// Feeds any `DatabaseUpdate` into the store (used by table workbench tests and shots).
    pub fn fake_update(&mut self, update: DatabaseUpdate, cx: &mut Context<Self>) -> bool {
        self.run(cx, |state| state.apply(update))
    }

    /// Seeds a table tab with a description, columns and rows for shots and view tests.
    pub fn fake_table_ready(
        &mut self,
        key: crate::database_table::DbTableKey,
        session_id: &str,
        desc: fugue_hostlink::DbTableDescription,
        response: fugue_hostlink::DbBrowseResponse,
        cx: &mut Context<Self>,
    ) {
        self.run(cx, |state| {
            state.open_table(key.clone(), None);
            let open_t = state.commands.pop().and_then(|cmd| match cmd {
                DatabaseCommand::OpenSession { ticket, .. } => Some(ticket),
                _ => None,
            });
            if let Some(ticket) = open_t {
                state.apply(DatabaseUpdate::SessionOpened { ticket, result: Ok(session_id.to_owned()) });
            }
            let (mut desc_t, mut browse_t) = (None, None);
            for cmd in std::mem::take(&mut state.commands) {
                match cmd {
                    DatabaseCommand::DescribeTable { ticket, .. } => desc_t = Some(ticket),
                    DatabaseCommand::BrowseTable { ticket, .. } => browse_t = Some(ticket),
                    _ => {}
                }
            }
            if let Some(ticket) = desc_t {
                state.apply(DatabaseUpdate::TableDescribed { ticket, result: Ok(Box::new(desc)) });
            }
            if let Some(ticket) = browse_t {
                state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(response)) });
            }
        });
    }
}
