//! The errors of the crate. A message names the step that failed and never a path or content; git's
//! own output is not kept, because it can repeat what it read.

use fugue_platform::errcode::{Code, Error as Coded};

pub use fugue_platform::errcode::Error;

/// The result of every call that can fail.
pub type Result<T> = std::result::Result<T, Coded>;

pub(crate) fn unavailable(what: &'static str) -> Error {
    Error::new(Code::Unavailable, format!("snapshot: {what}"))
}

pub(crate) fn internal(what: &'static str) -> Error {
    Error::new(Code::Internal, format!("snapshot: {what}"))
}

pub(crate) fn invalid(what: &'static str) -> Error {
    Error::new(Code::InvalidArgument, format!("snapshot: {what}"))
}

pub(crate) fn too_large(what: &'static str) -> Error {
    Error::new(Code::FailedPrecondition, format!("snapshot: {what}"))
}

pub(crate) fn timed_out(what: &'static str) -> Error {
    Error::new(Code::DeadlineExceeded, format!("snapshot: {what} exceeded its time cap"))
}

/// An I/O failure: only its kind is kept, since the message of an OS error can name a path.
pub(crate) fn io(what: &'static str, err: &std::io::Error) -> Error {
    Error::new(Code::Unavailable, format!("snapshot: {what}: {}", err.kind()))
}
