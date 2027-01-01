//! The tree of the Database state (FUG-528): connection, database, schema, objects, read one node at a time
//! and only when asked.
//!
//! What to keep:
//! - At most one read of a node runs. A refresh that comes during it sets `again` and the node is read once
//!   more, since the answer on its way may be from before the refresh.
//! - A node is asked by its own names, so its parents need not have been read. Only a connection node needs
//!   its record (for the engine): it waits, as `Loading` with ticket 0, for the one read of the connection.

use fugue_hostlink::{DatabaseCommand, DbEngine, DbIdent, DbNodeContent, DbNodeRead, RpcFailure};

use crate::database_errors::{failure, DbOp};
use crate::database_model::DatabaseState;
use crate::database_read::{DbNodeKey, DbRead, DbStatus};

/// A folder is read with its schema, so it is refreshed as its schema.
fn refreshed_as(key: &DbNodeKey) -> DbNodeKey {
    match (key, key.parent()) {
        (DbNodeKey::Folder { .. }, Some(schema)) => schema,
        _ => key.clone(),
    }
}

impl DatabaseState {
    pub fn node(&self, workspace_id: &str, key: &DbNodeKey) -> Option<&DbRead<DbNodeContent>> {
        self.workspaces.get(workspace_id)?.nodes.get(key)
    }

    pub fn node_status(&self, workspace_id: &str, key: &DbNodeKey) -> &DbStatus {
        self.node(workspace_id, key).map_or(&DbStatus::NotRead, |n| &n.status)
    }

    pub fn is_open(&self, workspace_id: &str, key: &DbNodeKey) -> bool {
        self.workspaces.get(workspace_id).is_some_and(|w| w.open.contains(key))
    }

    /// The nodes a person has open, in no order.
    pub fn open_nodes<'a>(&'a self, workspace_id: &str) -> impl Iterator<Item = &'a DbNodeKey> {
        self.workspaces.get(workspace_id).into_iter().flat_map(|w| w.open.iter())
    }

    /// The refresh was asked and the host has not answered; what is read again after it shows as `Loading`.
    pub fn is_refreshing(&self, workspace_id: &str, key: &DbNodeKey) -> bool {
        let key = refreshed_as(key);
        self.refreshes.values().any(|(w, k)| w == workspace_id && *k == key)
    }

    /// Opens a node and reads it if it was never read or its read failed, so this is also "Retry".
    pub(crate) fn open(&mut self, workspace_id: &str, key: &DbNodeKey) {
        if self.locked {
            return;
        }
        self.asked(workspace_id);
        self.workspace(workspace_id).open.insert(key.clone());
        match (key, key.parent()) {
            (DbNodeKey::Folder { .. }, Some(schema)) => self.open(workspace_id, &schema),
            _ if matches!(self.node_status(workspace_id, key), DbStatus::NotRead | DbStatus::Failed(_)) => {
                self.read_node(workspace_id, key);
            }
            _ => {}
        }
    }

    pub(crate) fn close(&mut self, workspace_id: &str, key: &DbNodeKey) {
        if let Some(workspace) = self.workspaces.get_mut(workspace_id) {
            workspace.open.remove(key);
        }
    }

    /// The caller knows that no read of the node runs.
    pub(crate) fn read_node(&mut self, workspace_id: &str, key: &DbNodeKey) {
        let read = match key.clone() {
            DbNodeKey::Connection { id } => {
                self.workspace(workspace_id).nodes.entry(key.clone()).or_default().begin(0);
                let known = self.connection(workspace_id, &id).and_then(DbRead::value).is_some_and(|c| c.engine != DbEngine::Unknown);
                return if known { self.read_under_connection(workspace_id, &id) } else { self.read_connection(workspace_id, &id) };
            }
            DbNodeKey::Database { id, database } => DbNodeRead::Schemas { id, database },
            DbNodeKey::Schema { id, database, schema } => DbNodeRead::Objects { id, database, schema },
            DbNodeKey::Folder { .. } => return,
        };
        self.ask_node(workspace_id, key.clone(), read);
    }

    fn ask_node(&mut self, workspace_id: &str, key: DbNodeKey, read: DbNodeRead) {
        let ticket = self.next_ticket();
        self.workspace(workspace_id).nodes.entry(key).or_default().begin(ticket);
        self.commands.push(DatabaseCommand::Node { ticket, workspace_id: workspace_id.to_owned(), read });
    }

    /// Goes on with a connection node that waits, now that the record is here.
    pub(crate) fn read_under_connection(&mut self, workspace_id: &str, id: &str) {
        let key = DbNodeKey::Connection { id: id.to_owned() };
        if !self.node(workspace_id, &key).is_some_and(|n| n.is_loading() && n.ticket == 0) {
            return;
        }
        let Some(connection) = self.connection(workspace_id, id).and_then(DbRead::value) else { return };
        let (engine, pinned) = (connection.engine, connection.database.clone());
        let id = id.to_owned();
        match engine {
            // MySQL has no level of databases: its schemas are directly under the connection.
            DbEngine::MySql => self.ask_node(workspace_id, key, DbNodeRead::Schemas { id, database: String::new() }),
            DbEngine::Postgres if pinned.is_empty() => self.ask_node(workspace_id, key, DbNodeRead::Databases { id }),
            // The connection names its database: there is nothing to ask.
            DbEngine::Postgres => {
                let only = DbNodeContent::Databases(vec![DbIdent::of(pinned)]);
                self.workspace(workspace_id).nodes.entry(key).or_default().set(only);
            }
            DbEngine::Unknown => {
                self.workspace(workspace_id).nodes.entry(key).or_default().fail(failure("unknown_setting", DbOp::Read));
            }
        }
    }

    pub(crate) fn node_answered(&mut self, ticket: u64, result: Result<DbNodeContent, RpcFailure>) -> bool {
        let found = self.workspaces.iter().find_map(|(workspace_id, w)| {
            let (key, node) = w.nodes.iter().find(|(_, node)| node.takes(ticket))?;
            Some((workspace_id.clone(), key.clone(), node.again))
        });
        let Some((workspace_id, key, again)) = found else { return false };
        let shown = self.is_open(&workspace_id, &key);
        let Some(node) = self.workspace(&workspace_id).nodes.get_mut(&key) else { return false };
        match result {
            _ if again && shown => {
                (node.status, node.ticket) = (DbStatus::NotRead, 0);
                self.read_node(&workspace_id, &key);
            }
            // Old, and closed since: forgotten, so that it is read anew when it is opened.
            _ if again => {
                self.workspace(&workspace_id).nodes.remove(&key);
            }
            Ok(content) => node.set(content),
            Err(e) => node.fail(failure(&e.code, DbOp::Read)),
        }
        true
    }

    /// Asks the host to drop its cache under `key`; what is open there is read again when it has.
    pub(crate) fn refresh(&mut self, workspace_id: &str, key: &DbNodeKey) {
        let key = &refreshed_as(key);
        if self.locked || self.is_refreshing(workspace_id, key) {
            return;
        }
        let (database, schema) = match key {
            DbNodeKey::Database { database, .. } => (database.clone(), String::new()),
            DbNodeKey::Schema { database, schema, .. } => (database.clone(), schema.clone()),
            _ => (String::new(), String::new()),
        };
        self.asked(workspace_id);
        let ticket = self.next_ticket();
        self.refreshes.insert(ticket, (workspace_id.to_owned(), key.clone()));
        let (workspace_id, id) = (workspace_id.to_owned(), key.id().to_owned());
        self.commands.push(DatabaseCommand::Refresh { ticket, workspace_id, id, database, schema });
    }

    pub(crate) fn refreshed(&mut self, ticket: u64, result: Result<(), RpcFailure>) -> bool {
        let Some((workspace_id, target)) = self.refreshes.remove(&ticket) else { return false };
        let workspace = self.workspace(&workspace_id);
        if let Err(e) = result {
            let node = workspace.nodes.entry(target).or_default();
            // A read that runs gives its own answer.
            if !node.is_loading() {
                node.fail(failure(&e.code, DbOp::Read));
            }
            return true;
        }
        // What is closed is forgotten, so that it is read anew when it is opened. A read that runs is kept for its
        // answer: forgetting it would let a second one start beside it.
        workspace.nodes.retain(|key, node| !target.covers(key) || *key == target || node.is_loading() || workspace.open.contains(key));
        let stale: Vec<DbNodeKey> =
            workspace.nodes.keys().chain(workspace.open.iter().filter(|k| !workspace.nodes.contains_key(*k))).cloned().collect();
        for key in stale.into_iter().filter(|key| target.covers(key)) {
            match self.workspace(&workspace_id).nodes.get_mut(&key) {
                // A node that waits for its connection has not asked yet.
                Some(node) if node.is_loading() => node.again = node.ticket != 0,
                _ => self.read_node(&workspace_id, &key),
            }
        }
        true
    }
}
