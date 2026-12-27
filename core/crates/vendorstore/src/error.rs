//! The refusals a caller can tell apart, and the errors that carry them.

use std::fmt;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::{db_error, rusqlite};

/// Why the store refused a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The expected sequence or revision was not the stored one: somebody else wrote first.
    SequenceConflict,
    /// Only a resume reopens a closed session, so retrying any other write cannot succeed.
    SessionClosed,
    SessionNotFound,
    TurnNotOpen,
    ItemNotFound,
    /// The session was purged: nothing brings it back.
    Purged,
    VaultLocked,
    PayloadLimit,
    /// The change journal no longer reaches back to the cursor: resynchronise from a snapshot.
    ChangeCursorTooOld,
    /// The command was claimed for delivery before.
    CommandClaimed,
}

impl Refusal {
    fn parts(self) -> (Code, &'static str, &'static str) {
        match self {
            Self::SequenceConflict => (Code::FailedPrecondition, "vendor event sequence conflict", "sequence_conflict"),
            Self::SessionClosed => (Code::FailedPrecondition, "vendor session closed", "session_closed"),
            Self::SessionNotFound => (Code::NotFound, "vendor session not found", "session_not_found"),
            Self::TurnNotOpen => (Code::NotFound, "vendor turn not open", "turn_not_open"),
            Self::ItemNotFound => (Code::NotFound, "transcript item not found", "item_not_found"),
            Self::Purged => (Code::FailedPrecondition, "vendor session purged", "purged"),
            Self::VaultLocked => (Code::FailedPrecondition, "vault is locked", "vault_locked"),
            Self::PayloadLimit => (Code::FailedPrecondition, "session payload limit exceeded", "payload_limit"),
            Self::ChangeCursorTooOld => {
                (Code::FailedPrecondition, "the vendor session change cursor is older than the retained journal", "change_cursor_too_old")
            }
            Self::CommandClaimed => (Code::FailedPrecondition, "the command was claimed before", "command_claimed"),
        }
    }

    pub(crate) fn error(self) -> Error {
        let (code, message, _) = self.parts();
        Error::wrap(code, message, self)
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.parts().2)
    }
}

impl std::error::Error for Refusal {}

/// A constraint or a trigger of the schema refused a row: what was written is at fault, not the database.
#[derive(Debug)]
struct Constraint(Error);

impl fmt::Display for Constraint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Constraint {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// The first error of type `T` in `err`'s chain.
fn cause_of<T: std::error::Error + 'static>(err: &Error) -> Option<&T> {
    let mut link: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(current) = link {
        if let Some(found) = current.downcast_ref::<T>() {
            return Some(found);
        }
        link = current.source();
    }
    None
}

/// The refusal in `err`'s chain.
pub fn refusal_of(err: &Error) -> Option<Refusal> {
    cause_of::<Refusal>(err).copied()
}

/// Whether the store refused an append for what it asks, and not because the database failed (a full disk, an I/O
/// error, a busy file). Of several events appended together, one at a time meets the same refusal at the one at fault
/// and stores those before it.
pub fn refused(err: &Error) -> bool {
    refusal_of(err).is_some() || err.code() == Code::InvalidArgument || cause_of::<Constraint>(err).is_some()
}

/// A failure of storage or sealing, under the one code the Go host gives it.
pub(crate) fn unavailable(cause: impl Into<fugue_platform::errcode::Cause>) -> Error {
    Error::wrap(Code::Unavailable, "vendor store unavailable", cause)
}

/// For `map_err` on a database call: the result code, and none of the driver's text.
pub(crate) fn sql(what: &'static str) -> impl Fn(rusqlite::Error) -> Error {
    move |err| {
        let constraint = err.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation);
        let cause = db_error(what, err);
        if constraint {
            unavailable(Constraint(cause))
        } else {
            unavailable(cause)
        }
    }
}

pub(crate) fn invalid(message: &'static str) -> Error {
    Error::new(Code::InvalidArgument, message)
}
