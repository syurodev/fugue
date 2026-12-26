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

/// The refusal in `err`'s chain.
pub fn refusal_of(err: &Error) -> Option<Refusal> {
    let mut link: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(current) = link {
        if let Some(refusal) = current.downcast_ref::<Refusal>() {
            return Some(*refusal);
        }
        link = current.source();
    }
    None
}

/// A failure of storage or sealing, under the one code the Go host gives it.
pub(crate) fn unavailable(cause: impl Into<fugue_platform::errcode::Cause>) -> Error {
    Error::wrap(Code::Unavailable, "vendor store unavailable", cause)
}

/// For `map_err` on a database call: the result code, and none of the driver's text.
pub(crate) fn sql(what: &'static str) -> impl Fn(rusqlite::Error) -> Error {
    move |err| unavailable(db_error(what, err))
}

pub(crate) fn invalid(message: &'static str) -> Error {
    Error::new(Code::InvalidArgument, message)
}
