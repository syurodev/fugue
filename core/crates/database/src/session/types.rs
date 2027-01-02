//! Public types, constants, and error markers for query sessions (DB-11 to DB-15).

use std::error::Error as StdError;
use std::fmt;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::Kind;

pub use crate::pg::query::StatementError;
pub use crate::pg::value::{DbValue, DbValueKind, ResultColumn};

/// Maximum open (including opening) sessions per connection (Rule 10).
pub const MAX_SESSIONS_PER_CONNECTION: usize = 16;
/// Idle timeout for a session with no running statement (Rule 2).
pub const SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Poll interval for the idle deadline so an injected `FakeClock` can trigger expiry.
pub(crate) const SESSION_IDLE_POLL: Duration = Duration::from_secs(10);
/// Grace period a disconnected session stays orphaned before closing (FUG-313).
pub const SESSION_ORPHAN_GRACE: Duration = Duration::from_secs(30);
/// Poll interval for the orphan grace deadline so an injected `FakeClock` triggers expiry promptly.
pub(crate) const SESSION_ORPHAN_POLL: Duration = Duration::from_millis(50);
/// Maximum SQL size accepted by `RunQuery` (1 MiB, Rule 10).
pub const MAX_SQL_BYTES: usize = 1 << 20;
/// Maximum number of statements accepted by `RunQuery` (Rule 10).
pub const MAX_STATEMENTS: usize = 1000;
/// Default first-page row count when `page_rows == 0`.
pub const DEFAULT_PAGE_ROWS: usize = 500;
/// Maximum first-page row count.
pub const MAX_PAGE_ROWS: usize = 5000;
/// Maximum row data bytes in a single page (16 MiB, Rule 10).
pub const MAX_PAGE_BYTES: usize = 16 << 20;
/// Maximum budget for one `RunQuery` response (< 24 MiB, Rule 11).
pub const MAX_RUN_RESPONSE_BYTES: usize = 24 << 20;
/// Idle timeout for a suspended result cursor (Rule 4, DB-12).
pub const CURSOR_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Bound for sending `Close('P', "") + Sync` and waiting for `ReadyForQuery` (Item 3).
pub(crate) const CURSOR_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// Bound for writing `Terminate` on a potentially stalled socket (Item 3).
pub(crate) const TERMINATE_TIMEOUT: Duration = Duration::from_secs(2);
/// Initial row batch size for adaptive portal paging (Item 5).
pub const CURSOR_BATCH_INITIAL: usize = 16;
/// Maximum row batch size for adaptive portal paging (Item 5).
pub const CURSOR_BATCH_MAX_ROWS: usize = 512;
/// How long a session waits after sending `CancelRequest` before dropping the socket (Rule 5).
pub const CANCEL_STOP_WAIT: Duration = Duration::from_secs(30);

/// Carries `database.warning_required` reasons without SQL or server text (Rule 7).
#[derive(Debug)]
pub struct WarningRequired {
    pub reasons: Vec<String>,
}

impl fmt::Display for WarningRequired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the connection is prod and the statement writes")
    }
}

impl StdError for WarningRequired {}

pub(crate) fn warning_required(reasons: Vec<String>) -> Error {
    Error::wrap(Code::DatabaseWarningRequired, "the connection is prod and the statement writes", WarningRequired { reasons })
}

/// Extracts `warning_reasons` from a `database.warning_required` error.
pub fn warning_reasons_of(err: &Error) -> Option<&[String]> {
    err.source()?.downcast_ref::<WarningRequired>().map(|w| w.reasons.as_slice())
}

/// Marker attached to errors that the host maps to RPC `unimplemented`.
#[derive(Debug)]
struct SessionUnimplemented;

impl fmt::Display for SessionUnimplemented {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not yet implemented")
    }
}

impl StdError for SessionUnimplemented {}

pub(crate) fn session_unimplemented(message: &'static str) -> Error {
    Error::wrap(Code::FailedPrecondition, message, SessionUnimplemented)
}

/// Returns true when `err` should be answered as RPC `unimplemented`.
pub fn is_session_unimplemented(err: &Error) -> bool {
    err.source().is_some_and(|src| src.is::<SessionUnimplemented>())
}

pub(crate) fn session_not_found() -> Error {
    Error::new(Code::DatabaseSessionNotFound, "the session does not exist")
}

pub(crate) fn cursor_expired() -> Error {
    Error::new(Code::DatabaseCursorExpired, "the result cursor is closed")
}

/// Full value returned by `Database::fetch_cell`. `Debug` omits `data` (Rule 11).
#[derive(Clone, PartialEq, Eq)]
pub struct CellData {
    pub kind: DbValueKind,
    pub data: Vec<u8>,
    pub length: i64,
    pub truncated: bool,
}

impl fmt::Debug for CellData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CellData")
            .field("kind", &self.kind)
            .field("data_len", &self.data.len())
            .field("length", &self.length)
            .field("truncated", &self.truncated)
            .finish_non_exhaustive()
    }
}

/// Transaction state of a query session (Rule 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TxState {
    pub open: bool,
    pub failed: bool,
    pub running: bool,
}

/// Returned by `Database::open_session`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub session_id: String,
    pub connection_id: String,
}

/// Input to `Database::run_query`. `Debug` omits `sql` (Rule 9).
pub struct RunInput {
    pub session_id: String,
    pub workspace_id: String,
    pub sql: String,
    pub page_rows: usize,
    pub acknowledged_warning: bool,
}

impl fmt::Debug for RunInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunInput")
            .field("session_id", &self.session_id)
            .field("page_rows", &self.page_rows)
            .field("acknowledged_warning", &self.acknowledged_warning)
            .field("sql_len", &self.sql.len())
            .finish()
    }
}

/// Outcome of one statement in a `RunQuery` run.
#[derive(Clone, Debug)]
pub struct QueryResult {
    pub index: u32,
    pub kind: Kind,
    pub start_offset: u32,
    pub end_offset: u32,
    pub warnings: Vec<String>,
    pub columns: Vec<ResultColumn>,
    pub rows: Vec<Vec<DbValue>>,
    pub has_more: bool,
    pub cut: bool,
    pub rows_affected: i64,
    pub has_rows_affected: bool,
    pub duration_ms: i64,
    pub notices: Vec<String>,
    pub error: Option<StatementError>,
}

/// Outcome of a `RunQuery` call.
#[derive(Clone, Debug)]
pub struct RunOutput {
    pub query_id: String,
    pub results: Vec<QueryResult>,
}
