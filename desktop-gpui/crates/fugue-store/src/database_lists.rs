//! The lists of connections and what the vault withholds (FUG-528): when a list is read again, what its answer
//! does to every workspace, and a lock.

use fugue_hostlink::{DatabaseCommand, DbListing, RpcFailure};

use crate::database::DatabaseEvent;
use crate::database_errors::{failure, DbOp};
use crate::database_model::{names_only, DatabaseState, DbWorkspace};
use crate::database_read::DbStatus;

impl DatabaseState {
    /// Reads the list of a workspace, unless it is being read.
    pub(crate) fn read_list(&mut self, workspace_id: &str) {
        self.asked(workspace_id);
        // Quiet when a request starts the read. A person who joins it makes it theirs, and it stays so.
        let quiet = self.quiet;
        let workspace = self.workspace(workspace_id);
        let starts = !workspace.list.is_loading();
        workspace.quiet = quiet && (starts || workspace.quiet);
        if starts {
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

    pub(crate) fn listed(&mut self, ticket: u64, result: Result<DbListing, RpcFailure>) -> bool {
        let Some(workspace_id) = self.workspaces.iter().find(|(_, w)| w.list.takes(ticket)).map(|(id, _)| id.clone()) else {
            return false;
        };
        let quiet = std::mem::take(&mut self.workspace(&workspace_id).quiet);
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
        self.collapsing = quiet;
        for connection in listing.connections {
            // A read of this one alone that began after the list's is newer than what the list holds.
            if self.connection(&workspace_id, &connection.id).is_some_and(|slot| slot.begun > ticket) {
                continue;
            }
            // A record of the locked host holds names only, whatever its absent fields decode to.
            let connection = if listing.details_withheld { names_only(&connection) } else { connection };
            self.learn(&workspace_id, connection);
        }
        self.collapsing = false;
        // The vault was said to be open while this was read: the answer may be from before, and it took the details
        // of every workspace. Each is asked once more; those that were loading are being asked already.
        if listing.details_withheld && again {
            let dropped: Vec<String> =
                self.workspaces.iter().filter(|(_, w)| w.withheld && !w.list.is_loading()).map(|(id, _)| id.clone()).collect();
            for workspace_id in dropped {
                self.reread_list(&workspace_id);
            }
            self.events.push(DatabaseEvent::Available);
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
        self.drop_tables();
        self.test = None;
        self.end_parsing("locked");
    }
}
