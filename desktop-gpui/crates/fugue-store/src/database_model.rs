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

use fugue_hostlink::{DatabaseCommand, DatabaseUpdate, DbConnection, DbListing, DbNodeContent, DbNodeRead, DbSshChoice, RpcFailure};

use crate::database::DatabaseEvent;
use crate::database_actions::{DbTestRun, DbWrite};
use crate::database_errors::{failure, DbOp};
use crate::database_read::{DbNodeKey, DbRead, DbStatus};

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
    /// When a view last asked about this workspace, in the order of the tickets.
    asked: u64,
}

impl DbWorkspace {
    /// Everything read behind the vault goes. The listed connections keep their names; one asked for by id only
    /// goes altogether.
    fn drop_details(&mut self) {
        self.withheld = self.list.status != DbStatus::NotRead;
        self.nodes.clear();
        self.open.clear();
        self.drop_form();
        let listed = self.list.value.as_deref().unwrap_or_default();
        self.connections.retain(|id, _| listed.contains(id));
        for slot in self.connections.values_mut() {
            let names = slot.value.as_ref().map(names_only);
            *slot = DbRead { value: names, ..Default::default() };
        }
    }
}

#[derive(Default)]
pub struct DatabaseState {
    pub(crate) workspaces: HashMap<String, DbWorkspace>,
    pub(crate) refreshes: HashMap<u64, (String, DbNodeKey)>,
    pub(crate) test: Option<DbTestRun>,
    pub(crate) busy: Option<DbWrite>,
    pub(crate) parsing: HashSet<u64>,
    pub(crate) locked: bool,
    ticket: u64,
    pub(crate) commands: Vec<DatabaseCommand>,
    pub(crate) events: Vec<DatabaseEvent>,
}

/// What the host lists while the vault is locked.
fn names_only(c: &DbConnection) -> DbConnection {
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
        self.locked || self.workspaces.get(workspace_id).is_some_and(|w| w.withheld)
    }

    pub fn list_status(&self, workspace_id: &str) -> &DbStatus {
        self.workspaces.get(workspace_id).map_or(&DbStatus::NotRead, |w| &w.list.status)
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

    /// Reads the list of a workspace, unless it is being read.
    pub(crate) fn read_list(&mut self, workspace_id: &str) {
        self.asked(workspace_id);
        if !self.workspace(workspace_id).list.is_loading() {
            self.reread_list(workspace_id);
        }
    }

    /// A new read even while one runs: the one that runs started before what made this one needed.
    fn reread_list(&mut self, workspace_id: &str) {
        let ticket = self.next_ticket();
        self.workspace(workspace_id).list.begin(ticket);
        self.commands.push(DatabaseCommand::List { ticket, workspace_id: workspace_id.to_owned() });
    }

    /// A list on its way may have been answered in full before the lock: its new ticket makes that answer moot.
    fn reread_loading_lists(&mut self) {
        let loading: Vec<String> = self.workspaces.iter().filter(|(_, w)| w.list.is_loading()).map(|(id, _)| id.clone()).collect();
        for workspace_id in loading {
            self.reread_list(&workspace_id);
        }
    }

    /// Reads again every list that was asked for.
    pub(crate) fn reread_lists(&mut self) {
        let asked: Vec<String> =
            self.workspaces.iter().filter(|(_, w)| w.list.status != DbStatus::NotRead).map(|(id, _)| id.clone()).collect();
        for workspace_id in asked {
            self.reread_list(&workspace_id);
        }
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

    /// Takes a record the host gave. One that differs from what was known makes the tree under it read again.
    pub(crate) fn learn(&mut self, workspace_id: &str, connection: DbConnection) {
        let locked = self.locked;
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

    fn listed(&mut self, ticket: u64, result: Result<DbListing, RpcFailure>) -> bool {
        let Some(workspace_id) = self.workspaces.iter().find(|(_, w)| w.list.takes(ticket)).map(|(id, _)| id.clone()) else {
            return false;
        };
        let listing = match result {
            Ok(listing) => listing,
            Err(e) => {
                self.workspace(&workspace_id).list.fail(failure(&e.code, DbOp::Read));
                return true;
            }
        };
        let again = self.workspace(&workspace_id).list.again;
        let ids: Vec<String> = listing.connections.iter().map(|c| c.id.clone()).collect();
        let before = self.workspace(&workspace_id).list.value.take().unwrap_or_default();
        for gone in before.iter().filter(|id| !ids.contains(id)) {
            self.forget(&workspace_id, gone);
        }
        let locked = self.locked;
        let workspace = self.workspace(&workspace_id);
        workspace.list.set(ids);
        workspace.withheld = listing.details_withheld || locked;
        if listing.details_withheld {
            // The host is locked, whether the vault's own news is here yet or not: every workspace's details go.
            self.drop_details();
            self.reread_loading_lists();
        }
        for connection in listing.connections {
            // A read of this one alone that began after the list's is newer than what the list holds.
            if self.connection(&workspace_id, &connection.id).is_some_and(|slot| slot.begun > ticket) {
                continue;
            }
            // A record of the locked host holds names only, whatever its absent fields decode to.
            let connection = if listing.details_withheld { names_only(&connection) } else { connection };
            self.learn(&workspace_id, connection);
        }
        // The vault was said to be open while this was read: the answer may be from before.
        if listing.details_withheld && again {
            self.reread_list(&workspace_id);
            self.events.push(DatabaseEvent::Available);
        }
        true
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
        let workspace = self.workspace(&workspace_id);
        if let Some(slot) = workspace.connections.get_mut(&id) {
            slot.fail(failed.clone());
        }
        // The connection's node was waiting for this record.
        if let Some(node) = workspace.nodes.get_mut(&DbNodeKey::Connection { id }).filter(|n| n.is_loading() && n.ticket == 0) {
            node.fail(failed);
        }
        true
    }

    /// The vault locked or opened. False when that changes nothing. "Open", told again, also reads the lists
    /// that still hold names only: the app may never have heard of the lock, or the read after it failed. A
    /// list that is being read is not asked twice; it is marked, and read once more if it comes back withheld.
    pub(crate) fn set_vault_locked(&mut self, locked: bool) -> bool {
        if self.locked != locked {
            self.locked = locked;
            if locked {
                self.drop_details();
            } else {
                self.events.push(DatabaseEvent::Available);
            }
            self.reread_lists();
            return true;
        }
        if locked {
            return false;
        }
        let mut stale = Vec::new();
        for (id, workspace) in &mut self.workspaces {
            if workspace.list.is_loading() {
                workspace.list.again = true;
            } else if workspace.withheld {
                stale.push(id.clone());
            }
        }
        if stale.is_empty() {
            return false;
        }
        for workspace_id in stale {
            self.reread_list(&workspace_id);
        }
        self.events.push(DatabaseEvent::Available);
        true
    }

    fn drop_details(&mut self) {
        self.workspaces.values_mut().for_each(DbWorkspace::drop_details);
        self.refreshes.clear();
        self.test = None;
        self.end_parsing("locked");
    }

    fn is_waiting(&self) -> bool {
        let reading = |w: &DbWorkspace| {
            w.list.is_loading() || w.connections.values().any(DbRead::is_loading) || w.nodes.values().any(DbRead::is_loading)
        };
        let reading_form = self.workspaces.values().any(DbWorkspace::is_reading_form);
        self.busy.is_some()
            || !self.parsing.is_empty()
            || !self.refreshes.is_empty()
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
