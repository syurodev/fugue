//! Snapshot of `DbTableSession` rendered by `TableWorkbench` so `cx` borrows never overlap (FUG-531).

use fugue_store::{DbCountState, DbFailure, DbStatementError, DbTableSession, DbTableStatus};
use gpui::SharedString;

use crate::table::format::format_count;

pub(crate) struct ViewSnapshot {
    pub has_session: bool,
    pub counting: bool,
    pub running_query: bool,
    pub canceling: bool,
    pub disabled: bool,
    pub count_text: Option<SharedString>,
    pub status: DbTableStatus,
    pub describe_error: Option<DbFailure>,
    pub has_pending_warning: bool,
    pub needs_password: bool,
    pub session_closed: bool,
    pub cursor_expired: bool,
    pub has_rows: bool,
    pub at_row_cap: bool,
    pub count_failed: Option<DbFailure>,
    pub count_error: Option<DbStatementError>,
}

impl ViewSnapshot {
    pub fn from_session(session: Option<&DbTableSession>) -> Self {
        let Some(s) = session else {
            return Self {
                has_session: false,
                counting: false,
                running_query: false,
                canceling: false,
                disabled: true,
                count_text: None,
                status: DbTableStatus::Opening,
                describe_error: None,
                has_pending_warning: false,
                needs_password: false,
                session_closed: false,
                cursor_expired: false,
                has_rows: false,
                at_row_cap: false,
                count_failed: None,
                count_error: None,
            };
        };
        let count_text = match &s.count {
            DbCountState::Exact(n) => Some(format!("{} rows", format_count(*n)).into()),
            DbCountState::Counting { .. } => None,
            _ => s.estimated_rows().map(|n| format!("~{} rows", format_count(n)).into()),
        };
        let (count_failed, count_error) = match &s.count {
            DbCountState::Failed(f) => (Some(f.clone()), None),
            DbCountState::StatementError(e) => (None, Some(e.clone())),
            _ => (None, None),
        };
        Self {
            has_session: true,
            counting: s.count.is_counting(),
            running_query: s.is_running_query(),
            canceling: s.canceling,
            disabled: s.session_closed || s.session_id.is_none(),
            count_text,
            status: s.status.clone(),
            describe_error: s.describe_error.clone(),
            has_pending_warning: s.pending_warning.is_some(),
            needs_password: s.needs_password,
            session_closed: s.session_closed,
            cursor_expired: s.cursor_expired,
            has_rows: !s.rows.is_empty(),
            at_row_cap: s.at_row_cap,
            count_failed,
            count_error,
        }
    }
}
