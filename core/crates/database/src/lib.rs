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

mod connect;
mod databases;
mod history;
mod memory;
mod model;
mod mysql;
mod pg;
mod pool;
mod ports;
mod purge;
mod records;
mod remove;
mod running;
mod save;
mod scrub;
mod service;
mod sweep;
mod testconn;
mod time;
mod tls;
mod transport;
mod url;
mod validate;

pub use databases::{MAX_DATABASE_NAMES, MAX_DATABASE_NAME_BYTES};
pub use history::{HistoryEntry, Run, HISTORY_MAX_AGE, HISTORY_MAX_ENTRIES, HISTORY_PRUNE_EVERY, MAX_HISTORY_LIST, MAX_HISTORY_SQL_BYTES};
pub use model::{
    prod_like, Auth, Connection, Draft, Engine, Listed, Listing, SaveInput, SaveMode, Scope, ScopeKind, Secrets, Settings, SslChoice,
    SslMode, Summary, MAX_CONNECTIONS, MAX_SECRET_BYTES, MAX_URL_BYTES,
};
pub use pool::{Lease, POOL_IDLE_TIMEOUT};
pub use ports::{Answer, Host, SshConfigs, TunnelForward};
pub use service::{ConfigUser, Database, ParsedUrl, Parts};
pub use testconn::{StepEvent, TestInput, TestResult, TestStep, TestStepStatus, CONNECT_TIMEOUT};
pub use validate::validate_name;

#[cfg(test)]
mod tests;
