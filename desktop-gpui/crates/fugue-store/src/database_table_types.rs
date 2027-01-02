//! Types for per-tab table data sessions (FUG-531). State transitions live in `database_table.rs`
//! and `database_table_ops.rs`.

use std::sync::Arc;

use fugue_hostlink::{DbFkJump, DbResultColumn, DbRow, DbStatementError, DbTableDescription};
use tokio::sync::oneshot;

use crate::database_errors::DbFailure;

/// Default rows per page (DB-12) and grid row cap (DB-13).
pub const TABLE_PAGE_ROWS: usize = 500;
pub const TABLE_ROW_CAP: usize = 50_000;

/// Unique key of one open table tab: owning `TableTabs` id and exact `DbIdent.name` values.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DbTableKey {
    pub owner: u64,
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

/// State of one open table workbench tab. Rows, columns, and description are `Arc`-shared with the grid.
pub struct DbTableSession {
    pub key: DbTableKey,
    pub session_id: Option<String>,
    /// True after `database.session_not_found` or host disconnect. Never auto-re-runs.
    pub session_closed: bool,
    /// True after `database.cursor_expired` on `FetchPage`. Offers Reload.
    pub cursor_expired: bool,
    /// True after `database.password_required`. UI opens password dialog then retries.
    pub needs_password: bool,
    pub description: Option<Arc<DbTableDescription>>,
    pub describe_error: Option<DbFailure>,
    pub columns: Arc<Vec<DbResultColumn>>,
    /// Each row is shared on its own: the view holds the list while a page arrives, and appending then copies
    /// pointers, never the rows already loaded.
    pub rows: Arc<Vec<Arc<DbRow>>>,
    pub query_id: Option<String>,
    pub has_more: bool,
    pub at_row_cap: bool,
    /// Bumped whenever the result set is replaced (never on page append).
    pub generation: u64,
    pub filter: String,
    pub applied_filter: String,
    pub sort: Option<DbSort>,
    pub pending_sort: Option<Option<DbSort>>,
    pub pending_warning: Option<PendingBrowse>,
    pub pending_fk_jump: Option<DbFkJump>,
    pub canceling: bool,
    pub status: DbTableStatus,
    pub count: DbCountState,
    pub(crate) open_ticket: u64,
    pub(crate) describe_ticket: u64,
    pub(crate) browse_ticket: u64,
    pub(crate) page_ticket: u64,
    pub(crate) filter_gen: u64,
}

impl DbTableSession {
    pub(crate) fn new(key: DbTableKey, fk_jump: Option<DbFkJump>) -> Self {
        Self {
            key,
            session_id: None,
            session_closed: false,
            cursor_expired: false,
            needs_password: false,
            description: None,
            describe_error: None,
            columns: Arc::new(Vec::new()),
            rows: Arc::new(Vec::new()),
            query_id: None,
            has_more: false,
            at_row_cap: false,
            generation: 0,
            filter: String::new(),
            applied_filter: String::new(),
            sort: None,
            pending_sort: None,
            pending_warning: None,
            pending_fk_jump: fk_jump,
            canceling: false,
            status: DbTableStatus::Opening,
            count: DbCountState::Idle,
            open_ticket: 0,
            describe_ticket: 0,
            browse_ticket: 0,
            page_ticket: 0,
            filter_gen: 0,
        }
    }

    pub fn is_opening(&self) -> bool {
        self.open_ticket != 0
    }

    pub fn is_running_query(&self) -> bool {
        self.browse_ticket != 0 || self.page_ticket != 0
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
        self.describe_error = None;
        self.columns = Arc::new(Vec::new());
        self.rows = Arc::new(Vec::new());
        self.query_id = None;
        self.has_more = false;
        self.at_row_cap = false;
        self.generation += 1;
        self.pending_sort = None;
        self.pending_warning = None;
        self.pending_fk_jump = None;
        self.canceling = false;
        self.clear_count();
    }

    pub(crate) fn bump_filter(&mut self) {
        self.filter_gen += 1;
        self.clear_count();
    }
}
