//! Purpose: the local store: the data directory and its exclusive lock, the SQLite database
//! `fugue.db`, the schema migrations it shares with the Go host and the host incarnation. The Rust
//! port of `internal/storage`; a database either host wrote opens in the other.
//! Owner: Fugue core maintainers (FUG-603).
//! Callers: `fugue-hostd` (the data directory lock) and the crates that own tables.
//!
//! All database work goes through [`Store::call`]. It runs on one thread that owns both the
//! connection and the lock, so the lock cannot be released while a query still runs. Work on the
//! database must never be moved to `spawn_blocking`, which nothing tracks.

mod backup;
mod datadir;
mod db;
mod error;
mod host;
mod lock;
mod migrate;
mod store;

pub use backup::{list_backups, restore_backup, restore_unfinished, Backup, BACKUPS_DIR};
pub use db::{erase_log, scratch};
pub use error::db_error;
pub use host::HostIncarnation;
pub use lock::{DataDirLocked, DirLock, LOCK_FILE_NAME};
pub use migrate::SchemaUnsupported;
/// The SQLite binding the closures of [`Store::call`] are written against.
pub use rusqlite;
pub use store::Store;

/// The database file inside the data directory.
pub const DB_FILE_NAME: &str = "fugue.db";

#[cfg(test)]
mod tests;
