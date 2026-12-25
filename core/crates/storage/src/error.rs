//! SQLite errors, reduced to their result code. The driver's own text can quote the statement, a
//! value or a search expression, none of which may reach an error.

use fugue_platform::errcode::{Code, Error};

/// An `internal` error that says what failed and SQLite's extended result code, and nothing the
/// driver said about it.
// By value, so that `map_err(|err| db_error("...", err))` cannot keep the original around.
pub fn db_error(what: &'static str, err: rusqlite::Error) -> Error {
    let cause = match err.sqlite_error() {
        Some(failure) => format!("sqlite result code {}", failure.extended_code),
        None => "sqlite driver error".to_owned(),
    };
    Error::wrap(Code::Internal, what, cause)
}
