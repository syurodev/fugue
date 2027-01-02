//! Purpose: database connections: their records and rules, the passwords by save mode, the reading
//! of connection URLs and the query history. The Rust port of that part of `internal/database`
//! (FUG-672); the stored rows and sealed bytes are the ones the Go host writes.
//! Owner: database module (FUG-672).
//! Callers: the database service of `fugue-hostd`. The service decides who may call: this crate
//! trusts the workspace id and the connection id it is given.
//!
//! A password is never in a record, an answer, an error or a `Debug` output. While the vault is
//! locked a list gives names only, every other call is refused and the secrets held in memory are
//! dropped.

mod agent;
mod catalog;
mod connect;
mod databases;
mod export;
mod history;
mod history_agent;
mod memory;
mod model;
mod mysql;
mod pg;
mod pool;
mod ports;
mod provide;
mod purge;
mod records;
mod remove;
mod running;
mod save;
mod scrub;
mod service;
mod session;
mod sweep;
mod testconn;
mod time;
mod tls;
mod transport;
mod url;
mod validate;

pub use agent::{
    mask_agent_text, redact_agent_literals, AgentCall, AgentColumn, AgentConnection, AgentError, AgentLimits, AgentResult, AgentSchemaData,
    AgentSchemaReq, AgentSchemaResult, AgentTestResult, AgentTestStep, AgentTextMask, AGENT_HOST_GRACE, AGENT_MAX_BYTES,
    AGENT_MAX_CELL_BYTES, AGENT_MAX_CONCURRENT, AGENT_MAX_ROWS, AGENT_MAX_SQL_BYTES, AGENT_STATEMENT_TIMEOUT,
};
pub use catalog::{
    is_catalog_unimplemented, Column, Completion, CompletionColumn, CompletionSchema, CompletionTable, Ddl, FkDirection, ForeignKey, Ident,
    Index, Key, Object, ObjectKind, ObjectList, SchemaInfo, SchemaList, TableDescription, Warning, CATALOG_OUTER_TIMEOUT,
    MAX_CACHED_ITEM_BYTES, MAX_CACHED_TABLES, MAX_CATALOG_CACHE_BYTES, MAX_CATALOG_CACHE_ENTRIES, MAX_CATALOG_COMMENT_BYTES,
    MAX_CATALOG_NAME_BYTES, MAX_CATALOG_RESPONSE_BYTES, MAX_COMPLETION_BYTES, MAX_COMPLETION_COLUMNS, MAX_DDL_BYTES, MAX_KEY_COLUMNS,
    MAX_OBJECTS, MAX_SCHEMAS, MAX_TABLE_COLUMNS, MAX_TABLE_INDEXES, WARN_DDL_UNSUPPORTED, WARN_NOT_VISIBLE, WARN_PERMISSION_DENIED,
    WARN_SKIPPED_NAME, WARN_TRUNCATED,
};
pub use databases::{MAX_DATABASE_NAMES, MAX_DATABASE_NAME_BYTES};
pub use export::{
    ExportFormat, ExportGrant, ExportGrantInput, ExportInput, ExportOutput, EXPORT_GRANT_TTL, MAX_EXPORT_BYTES, MAX_EXPORT_CELL_BYTES,
    MAX_EXPORT_GRANTS, MAX_EXPORT_ROW_FRAME_BYTES,
};
pub use fugue_sqlclassify::Kind as StatementKind;
pub use history::{HistoryEntry, Run, HISTORY_MAX_AGE, HISTORY_MAX_ENTRIES, HISTORY_PRUNE_EVERY, MAX_HISTORY_LIST, MAX_HISTORY_SQL_BYTES};
pub use history_agent::AgentHistoryReq;
pub use model::{
    prod_like, Auth, Connection, Draft, Engine, Listed, Listing, SaveInput, SaveMode, Scope, ScopeKind, Secrets, Settings, SslChoice,
    SslMode, Summary, MAX_CONNECTIONS, MAX_SECRET_BYTES, MAX_URL_BYTES,
};
pub use pg::value::SourceTable;
pub use pool::{Lease, POOL_IDLE_TIMEOUT};
pub use ports::{Answer, Host, SshConfigs, TunnelForward};
pub use service::{ConfigUser, Database, ParsedUrl, Parts};
pub use session::{
    is_session_unimplemented, warning_reasons_of, BrowseInput, BrowseOutput, CellData, CountInput, CountOutput, DbValue, DbValueKind,
    FkJump, QueryResult, ResultColumn, RunInput, RunOutput, SessionInfo, StatementError, TxState, WarningRequired, BROWSE_ROW_CAP,
    CANCEL_STOP_WAIT, CURSOR_BATCH_MAX_ROWS, CURSOR_IDLE_TIMEOUT, DEFAULT_PAGE_ROWS, MAX_COUNTS_PER_CONNECTION, MAX_FETCH_CELL_BYTES,
    MAX_FILTER_BYTES, MAX_PAGE_BYTES, MAX_PAGE_ROWS, MAX_RUN_RESPONSE_BYTES, MAX_SERVICE_CELL_BYTES, MAX_SESSIONS_PER_CONNECTION,
    MAX_SESSION_CELL_BYTES, MAX_SQL_BYTES, MAX_STATEMENTS, SESSION_IDLE_TIMEOUT, SESSION_ORPHAN_GRACE,
};
pub use testconn::{StepEvent, TestInput, TestResult, TestStep, TestStepStatus, CONNECT_TIMEOUT};
// What a form is judged by before it is saved: the same rules as a save.
pub use model::{MAX_COMMENT_CHARS, MAX_HOST_BYTES, MAX_IDENT_BYTES, MAX_NAME_CHARS, MAX_PATH_BYTES, MAX_SCOPE_ID_BYTES};
pub use validate::{
    default_ssl_mode, ssh_scope_fits, validate_client_pair, validate_comment, validate_database, validate_host, validate_name,
    validate_path, validate_user,
};

#[cfg(test)]
mod tests;
