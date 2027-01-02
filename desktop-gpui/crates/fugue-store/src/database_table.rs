//! Per-tab table data session state (FUG-531): opening, closing, reloading, cancellation, and vault-lock cleanup.
//! Types live in `database_table_types.rs`; browse, paging, sort, warning confirmation, and count live in `database_table_ops.rs`.
//!
//! What to keep:
//! - Each tab holds its own session id and tickets. Answers for closed tabs or older tickets are dropped.
//! - Abandoned `OpenSession` tickets are remembered so their sessions are closed when they arrive.
//! - `session_not_found` NEVER auto-re-runs a browse (a filter can call a function that writes).
//! - No cell value, filter, or SQL is ever printed in `Debug`.

use fugue_hostlink::{DatabaseCommand, DbEngine, DbFkJump};

use crate::database_errors::{failure, DbFailure, DbOp, MYSQL_UNSUPPORTED, NO_DATABASE_SET};
use crate::database_model::DatabaseState;
pub use crate::database_table_types::{
    DbCountState, DbSort, DbTableKey, DbTableSession, DbTableStatus, PendingBrowse, TABLE_PAGE_ROWS, TABLE_ROW_CAP,
};

impl DatabaseState {
    pub fn table_session(&self, key: &DbTableKey) -> Option<&DbTableSession> {
        self.tables.get(key)
    }

    /// Opens a table tab session, or runs `fk_jump` if the tab is already open.
    pub(crate) fn open_table(&mut self, key: DbTableKey, fk_jump: Option<DbFkJump>) {
        if self.locked {
            let mut tab = DbTableSession::new(key.clone(), None);
            tab.status = DbTableStatus::Failed(failure("locked", DbOp::OpenSession));
            self.tables.insert(key, tab);
            return;
        }
        if let Some(existing) = self.tables.get(&key) {
            if fk_jump.is_none() {
                return;
            }
            if existing.is_opening() {
                if let Some(tab) = self.tables.get_mut(&key) {
                    tab.pending_fk_jump = fk_jump;
                }
                return;
            }
            if existing.is_running_query() {
                return;
            }
            if existing.session_id.is_some() && !existing.session_closed {
                if let Some(jump) = fk_jump {
                    self.browse_with_jump(&key, jump);
                }
                return;
            }
        }
        if let Some(old) = self.tables.remove(&key) {
            if old.open_ticket != 0 {
                self.abandoned_opens.insert(old.open_ticket, old.key.workspace_id.clone());
            }
            self.close_session_commands(&old);
        }
        self.tables.insert(key.clone(), DbTableSession::new(key.clone(), fk_jump));
        self.start_open_session(&key);
    }

    pub(crate) fn start_open_session(&mut self, key: &DbTableKey) {
        if self.locked {
            if let Some(tab) = self.tables.get_mut(key) {
                tab.status = DbTableStatus::Failed(failure("locked", DbOp::OpenSession));
            }
            return;
        }
        let record = self.detailed(&key.workspace_id, &key.connection_id).cloned();
        if let Some(conn) = &record {
            if conn.engine == DbEngine::MySql {
                if let Some(tab) = self.tables.get_mut(key) {
                    tab.session_id = None;
                    tab.open_ticket = 0;
                    tab.needs_password = false;
                    tab.status = DbTableStatus::Failed(DbFailure { code: "unimplemented".to_owned(), message: MYSQL_UNSUPPORTED });
                }
                return;
            }
            if conn.engine == DbEngine::Postgres && conn.database.is_empty() {
                if let Some(tab) = self.tables.get_mut(key) {
                    tab.session_id = None;
                    tab.open_ticket = 0;
                    tab.needs_password = false;
                    tab.status = DbTableStatus::Failed(DbFailure { code: "unimplemented".to_owned(), message: NO_DATABASE_SET });
                }
                return;
            }
        }
        // Set `database` only when the tree shows another database of a connection saved without one.
        let database = match &record {
            Some(conn) if conn.database.is_empty() && !key.database.is_empty() => key.database.clone(),
            _ => String::new(),
        };
        let ticket = self.next_ticket();
        if let Some(tab) = self.tables.get_mut(key) {
            if tab.open_ticket != 0 {
                self.abandoned_opens.insert(tab.open_ticket, key.workspace_id.clone());
            }
            tab.session_id = None;
            tab.session_closed = false;
            tab.cursor_expired = false;
            tab.needs_password = false;
            tab.open_ticket = ticket;
            tab.describe_ticket = 0;
            tab.browse_ticket = 0;
            tab.page_ticket = 0;
            tab.pending_sort = None;
            tab.pending_warning = None;
            tab.canceling = false;
            tab.status = DbTableStatus::Opening;
        }
        self.commands.push(DatabaseCommand::OpenSession {
            ticket,
            workspace_id: key.workspace_id.clone(),
            connection_id: key.connection_id.clone(),
            database,
        });
    }

    pub(crate) fn session_opened(&mut self, ticket: u64, result: Result<String, fugue_hostlink::RpcFailure>) -> bool {
        if let Some(workspace_id) = self.abandoned_opens.remove(&ticket) {
            if let Ok(session_id) = result {
                let close_ticket = self.next_ticket();
                self.commands.push(DatabaseCommand::CloseSession { ticket: close_ticket, workspace_id, session_id });
            }
            return false;
        }
        let Some(key) = self.tables.iter().find(|(_, t)| t.open_ticket == ticket && ticket != 0).map(|(k, _)| k.clone()) else {
            return false;
        };
        let session_id = match result {
            Ok(id) => id,
            Err(err) => {
                let is_mysql = self.detailed(&key.workspace_id, &key.connection_id).is_some_and(|c| c.engine == DbEngine::MySql);
                if let Some(tab) = self.tables.get_mut(&key) {
                    tab.open_ticket = 0;
                    tab.needs_password = err.code == "database.password_required";
                    let mapped = if err.code == "unimplemented" && is_mysql {
                        DbFailure { code: err.code, message: MYSQL_UNSUPPORTED }
                    } else {
                        failure(&err.code, DbOp::OpenSession)
                    };
                    tab.status = DbTableStatus::Failed(mapped);
                }
                return true;
            }
        };
        let (jump, filter, sort) = match self.tables.get_mut(&key) {
            Some(tab) => {
                tab.open_ticket = 0;
                tab.session_id = Some(session_id.clone());
                tab.session_closed = false;
                tab.needs_password = false;
                (tab.pending_fk_jump.take(), tab.filter.clone(), tab.sort)
            }
            None => return false,
        };
        self.send_describe(&key);
        self.send_browse(&key, filter, sort, jump, false);
        true
    }

    /// Cancels running work and closes the session, then removes the tab so late answers are dropped.
    pub(crate) fn close_table(&mut self, key: &DbTableKey) {
        let Some(mut tab) = self.tables.remove(key) else { return };
        if tab.open_ticket != 0 {
            self.abandoned_opens.insert(tab.open_ticket, tab.key.workspace_id.clone());
        }
        tab.clear_count();
        self.close_session_commands(&tab);
    }

    pub(crate) fn reload_table(&mut self, key: &DbTableKey) {
        let Some(tab) = self.tables.get(key) else { return };
        if tab.is_opening() || tab.is_running_query() {
            return;
        }
        let has_session = tab.session_id.is_some() && !tab.session_closed;
        let has_desc = tab.description.is_some();
        let filter = tab.filter.clone();
        let sort = tab.sort;
        if !has_session {
            self.start_open_session(key);
            return;
        }
        if let Some(tab) = self.tables.get_mut(key) {
            tab.cursor_expired = false;
            tab.needs_password = false;
            tab.pending_warning = None;
            tab.describe_error = None;
        }
        if !has_desc {
            self.send_describe(key);
        }
        self.send_browse(key, filter, sort, None, false);
    }

    pub(crate) fn cancel_query(&mut self, key: &DbTableKey) -> bool {
        let (workspace_id, session_id) = {
            let Some(tab) = self.tables.get(key) else { return false };
            if !tab.is_running_query() || tab.canceling {
                return false;
            }
            let Some(session_id) = tab.session_id.clone() else { return false };
            (tab.key.workspace_id.clone(), session_id)
        };
        let ticket = self.next_ticket();
        if let Some(tab) = self.tables.get_mut(key) {
            tab.canceling = true;
        }
        self.commands.push(DatabaseCommand::CancelQuery { ticket, workspace_id, session_id });
        true
    }

    pub(crate) fn close_session_commands(&mut self, tab: &DbTableSession) {
        let Some(session_id) = tab.session_id.clone() else { return };
        if tab.is_running_query() {
            let ticket = self.next_ticket();
            self.commands.push(DatabaseCommand::CancelQuery {
                ticket,
                workspace_id: tab.key.workspace_id.clone(),
                session_id: session_id.clone(),
            });
        }
        let ticket = self.next_ticket();
        self.commands.push(DatabaseCommand::CloseSession { ticket, workspace_id: tab.key.workspace_id.clone(), session_id });
    }

    /// Clears all table data and closes all sessions (called on vault lock).
    pub(crate) fn drop_tables(&mut self) {
        let tabs: Vec<DbTableSession> = std::mem::take(&mut self.tables).into_values().collect();
        for mut tab in tabs {
            if tab.open_ticket != 0 {
                self.abandoned_opens.insert(tab.open_ticket, tab.key.workspace_id.clone());
            }
            tab.clear_data();
            self.close_session_commands(&tab);
        }
    }

    /// Marks in-flight reads failed and sessions closed on host disconnect. Never auto-re-runs.
    pub(crate) fn disconnect_tables(&mut self) -> bool {
        self.abandoned_opens.clear();
        if self.tables.is_empty() {
            return false;
        }
        let lost = failure("unavailable", DbOp::Browse);
        for tab in self.tables.values_mut() {
            tab.open_ticket = 0;
            tab.describe_ticket = 0;
            tab.browse_ticket = 0;
            tab.page_ticket = 0;
            tab.canceling = false;
            tab.session_id = None;
            tab.session_closed = true;
            tab.clear_count();
            tab.status = DbTableStatus::Failed(lost.clone());
        }
        true
    }
}
