//! The state of the Database module (FUG-528): the connections of each workspace, what the vault withholds
//! and what a lost host ends. The tree is in `database_tree.rs`; saves, the pasted URL and the test are in
//! `database_actions.rs`. Pure, no GPUI: what is to be sent and told goes into two queues that the store
//! empties after each call.
//!
//! What to keep:
//! - Everything read is kept per workspace. Windows may show different workspaces, and an answer can only
//!   land in the workspace that asked.
//! - `ticket` is never reset. A slot takes only the answer with its own ticket, so an answer that is older
//!   than a write, a lock or a newer read is dropped.
//! - A read starts from a call (`read_list`, `read_connection`, `open`, `refresh`, `provide_password`) or
//!   reads again what was asked before. Looking at the state reads nothing.
//! - While the vault is locked only names are kept, and only the lists are asked for.
//! - A saved connection is kept as the host gave it. What is typed into a form stays in the form.

use std::collections::{HashMap, HashSet};

use fugue_hostlink::{DatabaseCommand, DatabaseUpdate, DbConnection, DbNodeContent, DbNodeRead, DbSshChoice, RpcFailure};

use crate::database::DatabaseEvent;
use crate::database_actions::{DbTestRun, DbWrite};
use crate::database_errors::{failure, DbOp};
use crate::database_read::{DbNodeKey, DbRead, DbStatus};
use crate::database_table::{DbTableKey, DbTableSession};

/// What was read for a workspace left long ago goes. Must stay above the number of windows the app opens
/// (`window_pool::MAX_WINDOWS`), or an idle window could lose the tree it shows.
const MAX_WORKSPACES: usize = 16;
const _: () = assert!(MAX_WORKSPACES > crate::window_pool::MAX_WINDOWS);

#[derive(Default)]
pub(crate) struct DbWorkspace {
    /// The ids in the host's order. The records are in `connections`, the one copy of each.
    pub(crate) list: DbRead<Vec<String>>,
    pub(crate) connections: HashMap<String, DbRead<DbConnection>>,
    pub(crate) nodes: HashMap<DbNodeKey, DbRead<DbNodeContent>>,
    pub(crate) open: HashSet<DbNodeKey>,
    /// What the form reads besides a record (`database_form.rs`).
    pub(crate) ssh: DbRead<Vec<DbSshChoice>>,
    pub(crate) form: HashMap<DbNodeRead, DbRead<DbNodeContent>>,
    /// The records are names only: from a lock, or a list the host gave while locked, until a list with the
    /// details comes. Only `listed` clears it.
    pub(crate) withheld: bool,
    /// The list that is being read was asked for by no person (FUG-520): what it changed is not read again.
    pub(crate) quiet: bool,
    /// When a view last asked about this workspace, in the order of the tickets.
    asked: u64,
}

impl DbWorkspace {
    /// Everything read behind the vault goes. The listed connections keep their names; one asked for by id only
    /// goes altogether.
    pub(crate) fn drop_details(&mut self) {
        self.withheld = self.list.status != DbStatus::NotRead;
        self.nodes.clear();
        self.open.clear();
        self.drop_form();
        let listed = self.list.value.as_deref().unwrap_or_default();
        // A connection that is gone stays said to be gone: a lock hides details, and it has none.
        self.connections.retain(|id, slot| listed.contains(id) || is_gone(slot));
        for slot in self.connections.values_mut().filter(|slot| !is_gone(slot)) {
            let names = slot.value.as_ref().map(names_only);
            *slot = DbRead { value: names, ..Default::default() };
        }
    }
}

#[derive(Default)]
pub struct DatabaseState {
    pub(crate) workspaces: HashMap<String, DbWorkspace>,
    pub(crate) refreshes: HashMap<u64, (String, DbNodeKey)>,
    pub(crate) tables: HashMap<DbTableKey, DbTableSession>,
    /// Tickets of `OpenSession` calls whose tab was closed or replaced before the host answered.
    pub(crate) abandoned_opens: HashMap<u64, String>,
    pub(crate) test: Option<DbTestRun>,
    pub(crate) busy: Option<DbWrite>,
    pub(crate) parsing: HashSet<u64>,
    pub(crate) locked: bool,
    ticket: u64,
    pub(crate) commands: Vec<DatabaseCommand>,
    pub(crate) events: Vec<DatabaseEvent>,
    /// Lists asked for now are for a request, not for a person.
    pub(crate) quiet: bool,
    /// A quiet list is being taken in.
    pub(crate) collapsing: bool,
}

/// Why only the names of a workspace's connections are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbWithheld {
    Locked,
    /// The vault is open and the list with the details is on its way.
    Loading,
    /// The vault is open and the details did not come.
    Missing,
}

fn says_not_found(code: &str) -> bool {
    matches!(code, "database.not_found" | "not_found")
}

/// The host or a newer list says there is no such connection.
fn is_gone(slot: &DbRead<DbConnection>) -> bool {
    slot.value.is_none() && matches!(&slot.status, DbStatus::Failed(f) if says_not_found(&f.code))
}

/// What the host lists while the vault is locked.
pub(crate) fn names_only(c: &DbConnection) -> DbConnection {
    DbConnection { id: c.id.clone(), name: c.name.clone(), scope: c.scope, workspace_id: c.workspace_id.clone(), ..Default::default() }
}

/// False for a record that holds only names: it says nothing a newer one could contradict.
pub(crate) fn has_details(c: &DbConnection) -> bool {
    *c != names_only(c)
}

impl DatabaseState {
    pub(crate) fn next_ticket(&mut self) -> u64 {
        self.ticket += 1;
        self.ticket
    }

    pub(crate) fn workspace(&mut self, workspace_id: &str) -> &mut DbWorkspace {
        self.workspaces.entry(workspace_id.to_owned()).or_default()
    }

    /// A view asks about this workspace: it is kept, and the one asked for longest ago goes to make room.
    pub(crate) fn asked(&mut self, workspace_id: &str) {
        if !self.workspaces.contains_key(workspace_id) && self.workspaces.len() >= MAX_WORKSPACES {
            if let Some(oldest) = self.workspaces.iter().min_by_key(|(_, w)| w.asked).map(|(id, _)| id.clone()) {
                self.workspaces.remove(&oldest);
                self.refreshes.retain(|_, (w, _)| *w != oldest);
            }
        }
        let now = self.next_ticket();
        self.workspace(workspace_id).asked = now;
    }

    /// Only the names of this workspace's connections are known: the vault is locked, or it opened and the list
    /// with the details is not here yet.
    pub fn is_withheld(&self, workspace_id: &str) -> bool {
        self.withheld(workspace_id).is_some()
    }

    pub fn withheld(&self, workspace_id: &str) -> Option<DbWithheld> {
        if self.locked {
            return Some(DbWithheld::Locked);
        }
        let workspace = self.workspaces.get(workspace_id).filter(|w| w.withheld)?;
        Some(if workspace.list.is_loading() { DbWithheld::Loading } else { DbWithheld::Missing })
    }

    pub fn list_status(&self, workspace_id: &str) -> &DbStatus {
        self.workspaces.get(workspace_id).map_or(&DbStatus::NotRead, |w| &w.list.status)
    }

    /// Whether a list of this workspace was ever read: an empty one that is read again is still empty.
    pub fn was_listed(&self, workspace_id: &str) -> bool {
        self.workspaces.get(workspace_id).is_some_and(|w| w.list.value().is_some())
    }

    /// The listed connections, in the host's order.
    pub fn connections<'a>(&'a self, workspace_id: &str) -> impl Iterator<Item = &'a DbConnection> {
        let workspace = self.workspaces.get(workspace_id);
        let ids = workspace.and_then(|w| w.list.value.as_deref()).unwrap_or_default();
        ids.iter().filter_map(move |id| workspace?.connections.get(id)?.value.as_ref())
    }

    /// One connection, whether it came with the list or was asked for by id.
    pub fn connection(&self, workspace_id: &str, id: &str) -> Option<&DbRead<DbConnection>> {
        self.workspaces.get(workspace_id)?.connections.get(id)
    }

    /// Whether the host or a newer list says there is no such connection. A read that only failed says nothing.
    pub fn is_deleted(&self, workspace_id: &str, id: &str) -> bool {
        self.connection(workspace_id, id).is_some_and(is_gone)
    }

    pub(crate) fn read_connection(&mut self, workspace_id: &str, id: &str) {
        if self.locked {
            return;
        }
        self.asked(workspace_id);
        if self.connection(workspace_id, id).is_some_and(DbRead::is_loading) {
            return;
        }
        let ticket = self.next_ticket();
        self.workspace(workspace_id).connections.entry(id.to_owned()).or_default().begin(ticket);
        self.commands.push(DatabaseCommand::Get { ticket, workspace_id: workspace_id.to_owned(), id: id.to_owned() });
    }

    /// The record of a connection with its details, or nothing while only its name is known.
    pub fn detailed(&self, workspace_id: &str, id: &str) -> Option<&DbConnection> {
        self.connection(workspace_id, id).and_then(DbRead::value).filter(|c| has_details(c))
    }

    /// Takes a record the host gave. One that differs from what was known makes the tree under it read again.
    pub(crate) fn learn(&mut self, workspace_id: &str, connection: DbConnection) {
        self.learn_as(workspace_id, connection, self.locked);
    }

    /// `learn`, keeping only the names when `locked`.
    pub(crate) fn learn_as(&mut self, workspace_id: &str, connection: DbConnection, locked: bool) {
        let connection = if locked { names_only(&connection) } else { connection };
        let id = connection.id.clone();
        let slot = self.workspace(workspace_id).connections.entry(id.clone()).or_default();
        let changed = slot.value.as_ref().is_some_and(|old| has_details(old) && *old != connection);
        slot.set(connection);
        if locked {
            slot.status = DbStatus::NotRead;
        } else if changed {
            self.changed(workspace_id, &id);
        } else {
            self.read_under_connection(workspace_id, &id);
        }
    }

    pub(crate) fn changed(&mut self, workspace_id: &str, id: &str) {
        self.drop_test_of(id);
        let workspace = self.workspace(workspace_id);
        workspace.nodes.retain(|key, _| key.id() != id);
        workspace.drop_form_of(id);
        // No person asked for the list that says so: what was open folds, and no server is read.
        if self.collapsing {
            self.workspace(workspace_id).open.retain(|key| key.id() != id);
        }
        let workspace = self.workspace(workspace_id);
        let open: Vec<DbNodeKey> = workspace.open.iter().filter(|key| key.id() == id).cloned().collect();
        for key in open {
            self.read_node(workspace_id, &key);
        }
    }

    /// The connection was deleted, or a newer list no longer has it.
    pub(crate) fn forget(&mut self, workspace_id: &str, id: &str) {
        self.drop_test_of(id);
        self.refreshes.retain(|_, (w, key)| w != workspace_id || key.id() != id);
        let workspace = self.workspace(workspace_id);
        workspace.nodes.retain(|key, _| key.id() != id);
        workspace.open.retain(|key| key.id() != id);
        workspace.drop_form_of(id);
        if let Some(ids) = &mut workspace.list.value {
            ids.retain(|listed| listed != id);
        }
        if let Some(slot) = workspace.connections.get_mut(id) {
            slot.value = None;
            slot.fail(failure("database.not_found", DbOp::Read));
        }
    }

    fn got(&mut self, ticket: u64, result: Result<Box<DbConnection>, RpcFailure>) -> bool {
        let found = self.workspaces.iter().find_map(|(workspace_id, w)| {
            let (id, _) = w.connections.iter().find(|(_, slot)| slot.takes(ticket))?;
            Some((workspace_id.clone(), id.clone()))
        });
        let Some((workspace_id, id)) = found else { return false };
        let code = match result {
            Ok(connection) if connection.id == id => {
                self.learn(&workspace_id, *connection);
                return true;
            }
            Ok(_) => "not_found".to_owned(),
            Err(e) => e.code,
        };
        let failed = failure(&code, DbOp::Read);
        let node = DbNodeKey::Connection { id: id.clone() };
        // The connection's node was waiting for this record.
        let waits = self.workspace(&workspace_id).nodes.get(&node).is_some_and(|n| n.is_loading() && n.ticket == 0);
        // Deleted: what was read of it goes. Any other failure says nothing of it, and it keeps what it had.
        if says_not_found(&code) {
            self.forget(&workspace_id, &id);
        } else if let Some(slot) = self.workspace(&workspace_id).connections.get_mut(&id) {
            slot.fail(failed.clone());
        }
        if waits {
            self.workspace(&workspace_id).nodes.entry(node).or_default().fail(failed);
        }
        true
    }

    fn is_waiting(&self) -> bool {
        let reading = |w: &DbWorkspace| {
            w.list.is_loading() || w.connections.values().any(DbRead::is_loading) || w.nodes.values().any(DbRead::is_loading)
        };
        let reading_form = self.workspaces.values().any(DbWorkspace::is_reading_form);
        self.busy.is_some()
            || !self.parsing.is_empty()
            || !self.refreshes.is_empty()
            || !self.tables.is_empty()
            || self.test.as_ref().is_some_and(|run| *run.status() == DbStatus::Loading)
            || self.workspaces.values().any(reading)
            || reading_form
    }

    /// The host is gone: what was being waited for has failed, so that nothing spins for ever. False when
    /// nothing was waited for.
    pub(crate) fn disconnected(&mut self) -> bool {
        if !self.is_waiting() {
            return false;
        }
        let lost = failure("unavailable", DbOp::Read);
        for workspace in self.workspaces.values_mut() {
            workspace.quiet = false;
            if workspace.list.is_loading() {
                workspace.list.fail(lost.clone());
            }
            for slot in workspace.connections.values_mut().filter(|s| s.is_loading()) {
                slot.fail(lost.clone());
            }
            for slot in workspace.nodes.values_mut().filter(|s| s.is_loading()) {
                slot.fail(lost.clone());
            }
            workspace.fail_form();
        }
        self.refreshes.clear();
        self.end_writes_and_test();
        self.disconnect_tables();
        true
    }

    /// The host is back. The lists are read again; the views ask for the rest.
    pub(crate) fn reconnected(&mut self) {
        self.reread_lists();
        self.events.push(DatabaseEvent::Available);
    }

    /// False when the answer was not waited for and was dropped.
    pub(crate) fn apply(&mut self, update: DatabaseUpdate) -> bool {
        match update {
            DatabaseUpdate::Listed { ticket, result } => self.listed(ticket, result),
            DatabaseUpdate::Got { ticket, result } => self.got(ticket, result),
            DatabaseUpdate::Node { ticket, result } if self.form_waits_for(ticket) => self.form_answered(ticket, result),
            DatabaseUpdate::Node { ticket, result } => self.node_answered(ticket, result),
            DatabaseUpdate::SshChoices { ticket, result } => self.ssh_answered(ticket, result),
            DatabaseUpdate::Refreshed { ticket, result } => self.refreshed(ticket, result),
            DatabaseUpdate::Written { ticket, result } => self.written(ticket, result),
            DatabaseUpdate::UrlParsed { ticket, result } => self.url_parsed(ticket, result),
            DatabaseUpdate::TestStep { ticket, step } => self.test_step(ticket, step),
            DatabaseUpdate::TestDone { ticket, result } => self.test_done(ticket, result),
            DatabaseUpdate::SessionOpened { ticket, result } => self.session_opened(ticket, result),
            DatabaseUpdate::SessionClosed { .. } | DatabaseUpdate::QueryCanceled { .. } => false,
            DatabaseUpdate::TableDescribed { ticket, result } => self.table_described(ticket, result),
            DatabaseUpdate::TableBrowsed { ticket, result } => self.table_browsed(ticket, result),
            DatabaseUpdate::PageFetched { ticket, result } => self.page_fetched(ticket, result),
            DatabaseUpdate::RowsCounted { ticket, result } => self.rows_counted(ticket, result),
        }
    }
}

#[cfg(test)]
#[path = "database_model_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "database_tree_tests.rs"]
mod tree_tests;
#[cfg(test)]
#[path = "database_upkeep_tests.rs"]
mod upkeep_tests;
