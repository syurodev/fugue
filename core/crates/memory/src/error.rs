//! What a memory operation refuses with. Every message is a fixed sentence or names a secret kind.
//! The refusal of an export also names entries, by id and by a label that holds no secret, at most
//! twenty and each cut short. No message carries anything else of an entry.

use std::error::Error as StdError;
use std::fmt;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::rusqlite;

/// A refused operation.
pub struct Failure {
    /// The coded error a client may see.
    pub error: Error,
    /// For a revision conflict, the revision the entry has.
    pub current_revision: Option<u64>,
}

impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.error, f)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.error, f)
    }
}

impl StdError for Failure {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(&self.error)
    }
}

impl Failure {
    /// The error's code.
    pub fn code(&self) -> Code {
        self.error.code()
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self { error, current_revision: None }
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(err: rusqlite::Error) -> Self {
        fugue_storage::db_error("workspace memory query", err).into()
    }
}

pub(crate) fn invalid(message: &str) -> Failure {
    Error::new(Code::InvalidArgument, message).into()
}

pub(crate) fn coded(code: Code, message: &str) -> Failure {
    Error::new(code, message).into()
}

pub(crate) fn not_found() -> Failure {
    coded(Code::NotFound, "workspace memory entry not found")
}

pub(crate) fn contains_secret(kind: &str) -> Failure {
    Error::new(Code::MemoryContainsSecret, format!("memory entry contains a detected secret ({kind})")).into()
}

pub(crate) fn too_large(message: &str) -> Failure {
    coded(Code::MemoryTooLarge, message)
}

pub(crate) fn label_taken() -> Failure {
    coded(Code::MemoryLabelTaken, "a valid memory entry with this label already exists in the workspace")
}

pub(crate) fn rate_limited() -> Failure {
    coded(Code::MemoryRateLimited, "workspace memory write rate limit exceeded for this session")
}

pub(crate) fn limit_reached() -> Failure {
    coded(Code::MemoryLimitReached, "workspace memory valid entry limit reached")
}

pub(crate) fn conflict(current_revision: u64) -> Failure {
    let error = Error::new(Code::MemoryRevisionConflict, "memory entry revision conflict");
    Failure { error, current_revision: Some(current_revision) }
}

pub(crate) fn import_invalid(message: &str) -> Failure {
    coded(Code::MemoryImportInvalid, message)
}

pub(crate) fn internal(message: &str) -> Failure {
    coded(Code::Internal, message)
}
