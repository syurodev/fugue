//! What a work item operation refuses with. Every message is a fixed sentence, or names a root the
//! caller sent or a revision number. No message carries a title, a step, a note or a snapshot.

use std::error::Error as StdError;
use std::fmt;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::rusqlite;

/// A refused operation.
pub struct Failure {
    /// The coded error a client may see.
    pub error: Error,
    /// For a revision conflict, the revision the item, note or board has.
    pub current_revision: Option<u64>,
}

impl Failure {
    /// The error's code.
    pub fn code(&self) -> Code {
        self.error.code()
    }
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

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self { error, current_revision: None }
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(err: rusqlite::Error) -> Self {
        fugue_storage::db_error("work item query", err).into()
    }
}

pub(crate) fn invalid(message: &str) -> Failure {
    Error::new(Code::InvalidArgument, message).into()
}

pub(crate) fn invalid_key(message: &str) -> Failure {
    Error::new(Code::WorkitemsInvalidKey, message).into()
}

pub(crate) fn not_found(message: &str) -> Failure {
    Error::new(Code::WorkitemsNotFound, message).into()
}

pub(crate) fn internal(message: &str) -> Failure {
    Error::new(Code::Internal, message).into()
}

pub(crate) fn locked() -> Failure {
    Error::new(Code::FailedPrecondition, "vault is locked").into()
}

pub(crate) fn root_not_in_workspace(root: &str) -> Failure {
    Error::new(Code::WorkitemsRootNotInWorkspace, format!("root {root} is not in the work item's workspace")).into()
}

pub(crate) fn conflict(entity: &str, current: u64) -> Failure {
    let error = Error::new(Code::WorkitemsRevisionConflict, format!("{entity} revision conflict (current {current})"));
    Failure { error, current_revision: Some(current) }
}
