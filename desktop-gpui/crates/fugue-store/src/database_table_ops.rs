//! Table workbench operations: `DescribeTable`, `BrowseTable`, `FetchPage`, sort, `warning_required`
//! confirmation, FK jumps, and `CountRows` (FUG-531).

use std::sync::Arc;

use fugue_hostlink::{
    DatabaseCommand, DbBrowseRequest, DbBrowseResponse, DbCountResult, DbFkJump, DbResult, DbTableDescription, RpcFailure,
};
use tokio::sync::oneshot;

use crate::database_errors::{table_failure, DbOp};
use crate::database_model::DatabaseState;
use crate::database_table::{DbCountState, DbSort, DbTableKey, DbTableStatus, PendingBrowse, TABLE_PAGE_ROWS, TABLE_ROW_CAP};

impl DatabaseState {
    pub(crate) fn send_describe(&mut self, key: &DbTableKey) {
        let ticket = self.next_ticket();
        if let Some(tab) = self.tables.get_mut(key) {
            tab.describe_ticket = ticket;
        }
        self.commands.push(DatabaseCommand::DescribeTable {
            ticket,
            workspace_id: key.workspace_id.clone(),
            id: key.connection_id.clone(),
            database: key.database.clone(),
            schema: key.schema.clone(),
            table: key.object.clone(),
        });
    }

    pub(crate) fn table_described(&mut self, ticket: u64, result: Result<Box<DbTableDescription>, RpcFailure>) -> bool {
        let Some(key) = self.tables.iter().find(|(_, t)| t.describe_ticket == ticket && ticket != 0).map(|(k, _)| k.clone()) else {
            return false;
        };
        if let Some(tab) = self.tables.get_mut(&key) {
            tab.describe_ticket = 0;
            match result {
                Ok(desc) => {
                    tab.description = Some(Arc::new(*desc));
                    tab.describe_error = None;
                }
                Err(err) => {
                    tab.describe_error = Some(table_failure(&err.code, DbOp::Describe));
                }
            }
        }
        true
    }

    pub(crate) fn browse_table(&mut self, key: &DbTableKey, filter: String) {
        let sort = self.tables.get(key).and_then(|t| t.sort);
        let Some(tab) = self.tables.get_mut(key) else { return };
        if tab.is_opening() || tab.is_running_query() {
            return;
        }
        tab.filter = filter.clone();
        tab.pending_fk_jump = None;
        tab.bump_filter();
        if tab.session_id.is_none() || tab.session_closed {
            self.start_open_session(key);
            return;
        }
        self.send_browse(key, filter, sort, None, false);
    }

    pub(crate) fn browse_with_jump(&mut self, key: &DbTableKey, jump: DbFkJump) {
        let Some(tab) = self.tables.get_mut(key) else { return };
        if tab.is_opening() || tab.is_running_query() {
            return;
        }
        tab.bump_filter();
        let sort = tab.sort;
        self.send_browse(key, String::new(), sort, Some(jump), false);
    }

    pub(crate) fn sort_table(&mut self, key: &DbTableKey, column_index: u32) {
        let Some(tab) = self.tables.get_mut(key) else { return };
        if tab.is_opening() || tab.is_running_query() || tab.session_id.is_none() || tab.session_closed {
            return;
        }
        let next = match tab.sort {
            Some(s) if s.column_index == column_index && !s.desc => Some(DbSort { column_index, desc: true }),
            Some(s) if s.column_index == column_index && s.desc => None,
            _ => Some(DbSort { column_index, desc: false }),
        };
        tab.pending_sort = Some(next);
        let filter = tab.applied_filter.clone();
        self.send_browse(key, filter, next, None, false);
    }

    pub(crate) fn acknowledge_warning(&mut self, key: &DbTableKey) {
        let pending = match self.tables.get_mut(key) {
            Some(tab) if !tab.is_running_query() => tab.pending_warning.take(),
            _ => return,
        };
        let Some(pending) = pending else { return };
        if let Some(tab) = self.tables.get_mut(key) {
            tab.pending_sort = Some(pending.sort);
        }
        self.send_browse(key, pending.filter, pending.sort, pending.fk_jump, true);
    }

    pub(crate) fn dismiss_warning(&mut self, key: &DbTableKey) {
        if let Some(tab) = self.tables.get_mut(key) {
            tab.pending_warning = None;
            tab.pending_sort = None;
            if matches!(tab.status, DbTableStatus::Failed(ref f) if f.code == "database.warning_required") {
                tab.status = DbTableStatus::Ready;
            }
        }
    }

    pub(crate) fn send_browse(
        &mut self,
        key: &DbTableKey,
        filter: String,
        sort: Option<DbSort>,
        fk_jump: Option<DbFkJump>,
        acknowledged_warning: bool,
    ) {
        let Some(session_id) = self.tables.get(key).and_then(|t| t.session_id.clone()) else { return };
        let ticket = self.next_ticket();
        let req = DbBrowseRequest {
            session_id,
            schema: key.schema.clone(),
            table: key.object.clone(),
            filter: filter.clone(),
            sort_column_index: sort.map(|s| s.column_index),
            sort_desc: sort.is_some_and(|s| s.desc),
            page_rows: TABLE_PAGE_ROWS as u32,
            acknowledged_warning,
            fk_jump: fk_jump.clone(),
        };
        if let Some(tab) = self.tables.get_mut(key) {
            tab.browse_ticket = ticket;
            tab.page_ticket = 0;
            tab.cursor_expired = false;
            tab.pending_warning = (!acknowledged_warning).then_some(PendingBrowse { filter, sort, fk_jump });
            tab.status = DbTableStatus::Loading;
        }
        self.commands.push(DatabaseCommand::BrowseTable { ticket, workspace_id: key.workspace_id.clone(), request: Box::new(req) });
    }

    pub(crate) fn table_browsed(&mut self, ticket: u64, result: Result<Box<DbBrowseResponse>, RpcFailure>) -> bool {
        let Some(key) = self.tables.iter().find(|(_, t)| t.browse_ticket == ticket && ticket != 0).map(|(k, _)| k.clone()) else {
            return false;
        };
        let Some(tab) = self.tables.get_mut(&key) else { return false };
        tab.browse_ticket = 0;
        tab.canceling = false;
        let response = match result {
            Ok(resp) => *resp,
            Err(err) => {
                if err.code != "database.warning_required" {
                    tab.pending_warning = None;
                    tab.pending_sort = None;
                    tab.has_more = false;
                }
                if err.code == "database.session_not_found" {
                    tab.session_id = None;
                    tab.session_closed = true;
                } else if err.code == "database.cursor_expired" {
                    tab.cursor_expired = true;
                }
                tab.status = DbTableStatus::Failed(table_failure(&err.code, DbOp::Browse));
                return true;
            }
        };
        tab.pending_warning = None;
        if let Some(err) = response.result.error {
            tab.pending_sort = None;
            tab.has_more = false;
            tab.status = DbTableStatus::StatementError(err);
            return true;
        }
        if let Some(applied_sort) = tab.pending_sort.take() {
            tab.sort = applied_sort;
        }
        if tab.applied_filter != response.applied_filter {
            tab.applied_filter = response.applied_filter.clone();
            tab.filter = response.applied_filter;
            tab.bump_filter();
        }
        tab.query_id = (!response.query_id.is_empty()).then_some(response.query_id);
        tab.columns = Arc::new(response.result.columns);
        let mut rows = response.result.rows;
        let capped = rows.len() > TABLE_ROW_CAP || (rows.len() == TABLE_ROW_CAP && response.result.has_more);
        rows.truncate(TABLE_ROW_CAP);
        tab.at_row_cap = capped;
        tab.has_more = !capped && response.result.has_more;
        tab.rows = Arc::new(rows.into_iter().map(Arc::new).collect());
        tab.generation += 1;
        tab.cursor_expired = false;
        tab.status = DbTableStatus::Ready;
        true
    }

    pub(crate) fn fetch_next_page(&mut self, key: &DbTableKey) {
        let (session_id, query_id, page_rows) = {
            let Some(tab) = self.tables.get_mut(key) else { return };
            if tab.session_closed || tab.cursor_expired || tab.page_ticket != 0 || tab.browse_ticket != 0 || !tab.has_more {
                return;
            }
            if tab.rows.len() >= TABLE_ROW_CAP {
                tab.at_row_cap = true;
                tab.has_more = false;
                return;
            }
            let (Some(session_id), Some(query_id)) = (tab.session_id.clone(), tab.query_id.clone()) else { return };
            let remaining = TABLE_ROW_CAP - tab.rows.len();
            (session_id, query_id, TABLE_PAGE_ROWS.min(remaining) as u32)
        };
        let ticket = self.next_ticket();
        if let Some(tab) = self.tables.get_mut(key) {
            tab.page_ticket = ticket;
            tab.status = DbTableStatus::LoadingMore;
        }
        self.commands.push(DatabaseCommand::FetchPage { ticket, workspace_id: key.workspace_id.clone(), session_id, query_id, page_rows });
    }

    pub(crate) fn page_fetched(&mut self, ticket: u64, result: Result<Box<DbResult>, RpcFailure>) -> bool {
        let Some(key) = self.tables.iter().find(|(_, t)| t.page_ticket == ticket && ticket != 0).map(|(k, _)| k.clone()) else {
            return false;
        };
        let Some(tab) = self.tables.get_mut(&key) else { return false };
        tab.page_ticket = 0;
        tab.canceling = false;
        let page = match result {
            Ok(page) => *page,
            Err(err) => {
                tab.has_more = false;
                if err.code == "database.session_not_found" {
                    tab.session_id = None;
                    tab.session_closed = true;
                } else if err.code == "database.cursor_expired" {
                    tab.cursor_expired = true;
                }
                tab.status = DbTableStatus::Failed(table_failure(&err.code, DbOp::Page));
                return true;
            }
        };
        if let Some(err) = page.error {
            tab.has_more = false;
            tab.status = DbTableStatus::StatementError(err);
            return true;
        }
        let room = TABLE_ROW_CAP.saturating_sub(tab.rows.len());
        let had_more = page.has_more || page.rows.len() > room;
        Arc::make_mut(&mut tab.rows).extend(page.rows.into_iter().take(room).map(Arc::new));
        if tab.rows.len() >= TABLE_ROW_CAP && had_more {
            tab.at_row_cap = true;
            tab.has_more = false;
        } else {
            tab.has_more = had_more;
        }
        tab.status = DbTableStatus::Ready;
        true
    }

    pub(crate) fn count_rows(&mut self, key: &DbTableKey) {
        let Some(tab) = self.tables.get(key) else { return };
        let Some(session_id) = tab.session_id.clone().filter(|_| !tab.session_closed) else { return };
        let filter = tab.applied_filter.clone();
        let filter_gen = tab.filter_gen;
        let (stop_tx, stop_rx) = oneshot::channel();
        let ticket = self.next_ticket();
        if let Some(tab) = self.tables.get_mut(key) {
            tab.count = DbCountState::Counting { ticket, filter_gen, stop: stop_tx };
        }
        self.commands.push(DatabaseCommand::CountRows {
            ticket,
            workspace_id: key.workspace_id.clone(),
            session_id,
            schema: key.schema.clone(),
            table: key.object.clone(),
            filter,
            stop: stop_rx,
        });
    }

    pub(crate) fn cancel_count(&mut self, key: &DbTableKey) -> bool {
        let Some(tab) = self.tables.get_mut(key) else { return false };
        if !tab.count.is_counting() {
            return false;
        }
        // Dropping the sender cancels `CountRows` in `database_link::dispatch`.
        tab.clear_count();
        true
    }

    pub(crate) fn rows_counted(&mut self, ticket: u64, result: Result<DbCountResult, RpcFailure>) -> bool {
        let found = self.tables.iter().find_map(|(key, tab)| match &tab.count {
            DbCountState::Counting { ticket: active, filter_gen, .. } if *active == ticket => Some((key.clone(), *filter_gen)),
            _ => None,
        });
        let Some((key, filter_gen)) = found else { return false };
        let Some(tab) = self.tables.get_mut(&key) else { return false };
        // Drop a count that returned for an older filter.
        if tab.filter_gen != filter_gen {
            tab.clear_count();
            return false;
        }
        tab.count = match result {
            Ok(count) => match count.error {
                Some(err) => DbCountState::StatementError(err),
                None => DbCountState::Exact(count.rows),
            },
            Err(err) => DbCountState::Failed(table_failure(&err.code, DbOp::Count)),
        };
        true
    }
}
