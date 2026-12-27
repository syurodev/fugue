//! The operating system's process table, as the tracker reads it.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::Arc;

use crate::sweep::Sweeper;

/// The parent, group and start of one live process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    pub token: String,
}

/// What a mark says of a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) enum Claim {
    /// The host adopted it from the spawn that has the mark.
    Mine,
    Other,
    /// A child of the host that ended while it was asked: what it handed on is not in the listing.
    Gone,
}

/// Why no start token was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenError {
    /// No live process has the pid.
    NotLive,
    /// The table cannot say.
    Unreadable,
}

/// What one periodic read learned.
pub(crate) enum SweepResult {
    /// The whole table: what a table without a cheaper periodic read gives.
    #[cfg(test)]
    Whole(HashMap<i32, Entry>),
    /// Only the processes read this time, and every pid that exists.
    Partial { entries: Vec<Entry>, listed: HashSet<i32> },
    /// The table holds nothing new and was not read.
    Unchanged,
}

pub(crate) trait Table: Send + Sync {
    /// Names the table read, so that trees of one table share a sweep.
    fn id(&self) -> String;
    /// Every live process.
    fn scan(&self) -> io::Result<Vec<Entry>>;
    fn start_token(&self, pid: i32) -> Result<String, TokenError>;
    /// Whether `entry` is a process the host adopted that came from the spawn marked `mark`
    /// (FUG-655).
    fn inherited(&self, _entry: &Entry, _mark: &str) -> Claim {
        Claim::Other
    }
    /// Whether `pid` is known to have left the host's unit for one of its own.
    fn moved(&self, _pid: i32) -> bool {
        false
    }
    /// The periodic read of this table.
    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper>;
}

/// Indexes the usable entries of a whole table.
pub(crate) fn index(entries: Vec<Entry>) -> HashMap<i32, Entry> {
    entries.into_iter().filter(|entry| entry.pid > 1 && !entry.token.is_empty()).map(|entry| (entry.pid, entry)).collect()
}

/// Whether the process recorded as `pid` and `token` runs.
pub(crate) fn recorded(table: &dyn Table, pid: i32, token: &str) -> Result<bool, TokenError> {
    match table.start_token(pid) {
        Ok(now) => Ok(now == token),
        Err(TokenError::NotLive) => Ok(false),
        Err(unreadable) => Err(unreadable),
    }
}

/// Whether the recorded process may still run: a table that cannot be read says nothing.
pub(crate) fn still_runs(table: &dyn Table, pid: i32, token: &str) -> bool {
    recorded(table, pid, token).unwrap_or(true)
}
