//! Per-tab table data session state (FUG-531): opening, closing, reloading, and vault-lock cleanup.
//! Browse, paging, sort, warning confirmation, and count handling live in `database_table_ops.rs`.
//!
//! What to keep:
//! - Each tab holds its own session id and tickets. Answers for closed tabs or older tickets are dropped.
//! - `session_not_found` NEVER auto-re-runs a browse (a filter can call a function that writes).
//! - No cell value, filter, or SQL is ever printed in `Debug`.

use fugue_hostlink::{DatabaseCommand, DbEngine, DbFkJump, DbResultColumn, DbRow, DbStatementError, DbTableDescription};
use tokio::sync::oneshot;

use crate::database_errors::{failure, DbFailure, DbOp, MYSQL_UNSUPPORTED};
use crate::database_model::DatabaseState;

/// Default rows per page (DB-12) and grid row cap (DB-13).
pub const TABLE_PAGE_ROWS: usize = 500;
pub const TABLE_ROW_CAP: usize = 50_000;

/// Unique key of one open table tab: exact `DbIdent.name` values.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DbTableKey {
    pub workspace_id: String,
    pub connection_id: String,
    pub database: String,
    pub schema: String,
    pub object: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbSort {
    pub column_index: u32,
    pub desc: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DbTableStatus {
    Opening,
    Loading,
    Ready,
    LoadingMore,
    Failed(DbFailure),
    StatementError(DbStatementError),
}

#[derive(Default)]
pub enum DbCountState {
    #[default]
    Idle,
    Counting {
        ticket: u64,
        filter_gen: u64,
        stop: oneshot::Sender<()>,
    },
    Exact(i64),
    Failed(DbFailure),
    StatementError(DbStatementError),
}

impl DbCountState {
    pub fn is_counting(&self) -> bool {
        matches!(self, Self::Counting { .. })
    }
}

/// Saved browse parameters when the host refuses with `database.warning_required`.
#[derive(Clone)]
pub struct PendingBrowse {
    pub filter: String,
    pub sort: Option<DbSort>,
    pub fk_jump: Option<DbFkJump>,
}

/// State of one open table workbench tab.
pub struct DbTableSession {
    pub key: DbTableKey,
    pub session_id: Option<String>,
    /// True after `database.session_not_found` or host disconnect. Never auto-re-runs.
    pub session_closed: bool,
    /// True after `database.cursor_expired` on `FetchPage`. Offers Reload.
    pub cursor_expired: bool,
    /// True after `database.password_required`. UI opens password dialog then retries.
    pub needs_password: bool,
    pub description: Option<DbTableDescription>,
    pub columns: Vec<DbResultColumn>,
    pub rows: Vec<DbRow>,
    pub query_id: Option<String>,
    pub has_more: bool,
    pub at_row_cap: bool,
    /// Bumped whenever the result set is replaced (never on page append).
    pub generation: u64,
    pub filter: String,
    pub applied_filter: String,
    pub sort: Option<DbSort>,
    pub pending_warning: Option<PendingBrowse>,
    pub pending_fk_jump: Option<DbFkJump>,
    pub status: DbTableStatus,
    pub count: DbCountState,
    pub(crate) open_ticket: u64,
    pub(crate) describe_ticket: u64,
    pub(crate) browse_ticket: u64,
    pub(crate) page_ticket: u64,
    pub(crate) filter_gen: u64,
}

impl DbTableSession {
    fn new(key: DbTableKey, fk_jump: Option<DbFkJump>) -> Self {
        Self {
            key,
            session_id: None,
            session_closed: false,
            cursor_expired: false,
            needs_password: false,
            description: None,
            columns: Vec::new(),
            rows: Vec::new(),
            query_id: None,
            has_more: false,
            at_row_cap: false,
            generation: 0,
            filter: String::new(),
            applied_filter: String::new(),
            sort: None,
            pending_warning: None,
            pending_fk_jump: fk_jump,
            status: DbTableStatus::Opening,
            count: DbCountState::Idle,
            open_ticket: 0,
            describe_ticket: 0,
            browse_ticket: 0,
            page_ticket: 0,
            filter_gen: 0,
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.status, DbTableStatus::Opening | DbTableStatus::Loading | DbTableStatus::LoadingMore)
    }

    pub fn estimated_rows(&self) -> Option<i64> {
        self.description.as_ref().map(|d| d.estimated_rows).filter(|&n| n >= 0)
    }

    pub(crate) fn clear_count(&mut self) {
        self.count = DbCountState::Idle;
    }

    pub(crate) fn clear_data(&mut self) {
        self.description = None;
        self.columns.clear();
        self.rows.clear();
        self.query_id = None;
        self.has_more = false;
        self.at_row_cap = false;
        self.generation += 1;
        self.pending_warning = None;
        self.pending_fk_jump = None;
        self.clear_count();
    }

    pub(crate) fn bump_filter(&mut self) {
        self.filter_gen += 1;
        self.clear_count();
    }
}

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
            if fk_jump.is_some() {
                if existing.session_id.is_some() && !existing.session_closed {
                    if let Some(jump) = fk_jump {
                        self.browse_with_jump(&key, jump);
                    }
                    return;
                }
            } else {
                return;
            }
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
        }
        // Set `database` only when the tree shows another database of a connection saved without one.
        let database = match &record {
            Some(conn) if conn.database.is_empty() && !key.database.is_empty() => key.database.clone(),
            _ => String::new(),
        };
        let ticket = self.next_ticket();
        if let Some(tab) = self.tables.get_mut(key) {
            tab.session_id = None;
            tab.session_closed = false;
            tab.cursor_expired = false;
            tab.needs_password = false;
            tab.open_ticket = ticket;
            tab.describe_ticket = 0;
            tab.browse_ticket = 0;
            tab.page_ticket = 0;
            tab.pending_warning = None;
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
        tab.clear_count();
        self.close_session_commands(&tab);
    }

    pub(crate) fn reload_table(&mut self, key: &DbTableKey) {
        let Some(tab) = self.tables.get(key) else { return };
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
        }
        if !has_desc {
            self.send_describe(key);
        }
        self.send_browse(key, filter, sort, None, false);
    }

    pub(crate) fn close_session_commands(&mut self, tab: &DbTableSession) {
        let Some(session_id) = tab.session_id.clone() else { return };
        if tab.browse_ticket != 0 || tab.page_ticket != 0 {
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
            tab.clear_data();
            self.close_session_commands(&tab);
        }
    }

    /// Marks in-flight reads failed and sessions closed on host disconnect. Never auto-re-runs.
    pub(crate) fn disconnect_tables(&mut self) -> bool {
        if self.tables.is_empty() {
            return false;
        }
        let lost = failure("unavailable", DbOp::Browse);
        for tab in self.tables.values_mut() {
            tab.open_ticket = 0;
            tab.describe_ticket = 0;
            tab.browse_ticket = 0;
            tab.page_ticket = 0;
            tab.session_id = None;
            tab.session_closed = true;
            tab.clear_count();
            tab.status = DbTableStatus::Failed(lost.clone());
        }
        true
    }
}
