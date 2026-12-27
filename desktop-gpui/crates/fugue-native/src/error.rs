//! Why a host start did not happen, as the UI needs it: each variant is a screen or a line, never a string to parse.

use std::path::PathBuf;

use thiserror::Error;

/// How a host that was started ended before it served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Exit code 8: another process holds the data directory.
    DataDirInUse,
    /// Exit code 9: the data directory holds a schema this Fugue cannot serve.
    StoreUnsupported,
    /// Any other non-zero exit.
    Exited(i32),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StartError {
    /// There is no host program where the app looks for it.
    #[error("no host program at {0}")]
    MissingExecutable(PathBuf),
    /// The host binary is a link, owned by someone else or writable by others.
    #[error("unsafe host executable: {0}")]
    UnsafeExecutable(String),
    /// A trust check on the data directory, its logs or the socket failed. Nothing was run.
    #[error("untrusted: {0}")]
    Untrusted(String),
    #[error("the host ended before it served")]
    Refused(Refusal),
    #[error("the host did not become ready in time")]
    Timeout,
    #[error("could not start the host: {0}")]
    Spawn(String),
}
