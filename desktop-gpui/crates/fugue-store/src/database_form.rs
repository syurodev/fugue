//! What the form of a connection asks for besides the connection itself (FUG-530): the SSH configurations to
//! choose from and, for a saved connection, its databases and every schema. Apart from the tree's nodes: these
//! schemas are read without the connection's filter.
//!
//! What to keep: the same rules as the tree. A read is ticketed, nothing is asked behind a lock, a lock drops
//! what was read, and a connection that changes or goes takes its reads with it.

use fugue_hostlink::{DatabaseCommand, DbNodeContent, DbNodeRead, DbSshChoice, RpcFailure};

use crate::database_errors::{failure, DbOp};
use crate::database_model::{DatabaseState, DbWorkspace};
use crate::database_read::DbRead;

fn connection_of(read: &DbNodeRead) -> &str {
    match read {
        DbNodeRead::Databases { id }
        | DbNodeRead::Schemas { id, .. }
        | DbNodeRead::Objects { id, .. }
        | DbNodeRead::AllSchemas { id, .. } => id,
    }
}

fn databases(id: &str) -> DbNodeRead {
    DbNodeRead::Databases { id: id.to_owned() }
}

fn all_schemas(id: &str, database: &str) -> DbNodeRead {
    DbNodeRead::AllSchemas { id: id.to_owned(), database: database.to_owned() }
}

impl DbWorkspace {
    pub(crate) fn drop_form(&mut self) {
        self.ssh = DbRead::default();
        self.form.clear();
    }

    /// The reads of a connection that changed or is gone say nothing about it any more.
    pub(crate) fn drop_form_of(&mut self, id: &str) {
        self.form.retain(|read, _| connection_of(read) != id);
    }

    pub(crate) fn is_reading_form(&self) -> bool {
        self.ssh.is_loading() || self.form.values().any(DbRead::is_loading)
    }

    /// The host is gone: a read that was waited for has failed.
    pub(crate) fn fail_form(&mut self) {
        let lost = failure("unavailable", DbOp::Read);
        if self.ssh.is_loading() {
            self.ssh.fail(lost.clone());
        }
        for slot in self.form.values_mut().filter(|slot| slot.is_loading()) {
            slot.fail(lost.clone());
        }
    }
}

impl DatabaseState {
    /// The SSH configurations a connection of this workspace may choose from.
    pub fn ssh_choices(&self, workspace_id: &str) -> Option<&DbRead<Vec<DbSshChoice>>> {
        self.workspaces.get(workspace_id).map(|w| &w.ssh)
    }

    /// The databases the server of a saved connection lists, once asked for.
    pub fn databases_of(&self, workspace_id: &str, id: &str) -> Option<&DbRead<DbNodeContent>> {
        self.workspaces.get(workspace_id)?.form.get(&databases(id))
    }

    /// Every schema the server of a saved connection has, once asked for.
    pub fn all_schemas(&self, workspace_id: &str, id: &str, database: &str) -> Option<&DbRead<DbNodeContent>> {
        self.workspaces.get(workspace_id)?.form.get(&all_schemas(id, database))
    }

    /// False when nothing was sent, so that a view that asks on every change of the store does not go round.
    pub(crate) fn read_ssh_choices(&mut self, workspace_id: &str) -> bool {
        if self.locked {
            return false;
        }
        self.asked(workspace_id);
        if self.workspace(workspace_id).ssh.is_loading() {
            return false;
        }
        let ticket = self.next_ticket();
        self.workspace(workspace_id).ssh.begin(ticket);
        self.commands.push(DatabaseCommand::SshChoices { ticket, workspace_id: workspace_id.to_owned() });
        true
    }

    pub(crate) fn read_databases(&mut self, workspace_id: &str, id: &str) -> bool {
        self.read_form(workspace_id, databases(id))
    }

    pub(crate) fn read_all_schemas(&mut self, workspace_id: &str, id: &str, database: &str) -> bool {
        self.read_form(workspace_id, all_schemas(id, database))
    }

    fn read_form(&mut self, workspace_id: &str, read: DbNodeRead) -> bool {
        if self.locked {
            return false;
        }
        self.asked(workspace_id);
        if self.workspace(workspace_id).form.get(&read).is_some_and(DbRead::is_loading) {
            return false;
        }
        let ticket = self.next_ticket();
        self.workspace(workspace_id).form.entry(read.clone()).or_default().begin(ticket);
        self.commands.push(DatabaseCommand::Node { ticket, workspace_id: workspace_id.to_owned(), read });
        true
    }

    /// Whether the answer of a node read is one the form waits for.
    pub(crate) fn form_waits_for(&self, ticket: u64) -> bool {
        self.workspaces.values().any(|w| w.form.values().any(|slot| slot.takes(ticket)))
    }

    pub(crate) fn form_answered(&mut self, ticket: u64, result: Result<DbNodeContent, RpcFailure>) -> bool {
        let Some(slot) = self.workspaces.values_mut().flat_map(|w| w.form.values_mut()).find(|slot| slot.takes(ticket)) else {
            return false;
        };
        match result {
            Ok(content) => slot.set(content),
            Err(e) => slot.fail(failure(&e.code, DbOp::Read)),
        }
        true
    }

    pub(crate) fn ssh_answered(&mut self, ticket: u64, result: Result<Vec<DbSshChoice>, RpcFailure>) -> bool {
        let Some(workspace) = self.workspaces.values_mut().find(|w| w.ssh.takes(ticket)) else { return false };
        match result {
            Ok(choices) => workspace.ssh.set(choices),
            Err(e) => workspace.ssh.fail(failure(&e.code, DbOp::Read)),
        }
        true
    }
}

#[cfg(test)]
#[path = "database_form_tests.rs"]
mod tests;
