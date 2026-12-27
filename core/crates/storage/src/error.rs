//! SQLite errors, reduced to their result code. The driver's own text can quote the statement, a
//! value or a search expression, none of which may reach an error.

use fugue_platform::errcode::{Code, Error};
use rusqlite::ErrorCode;

/// An `internal` error that says what failed and SQLite's extended result code, and nothing the
/// driver said about it.
// By value, so that `map_err(|err| db_error("...", err))` cannot keep the original around.
pub fn db_error(what: &'static str, err: rusqlite::Error) -> Error {
    let cause = match err.sqlite_error() {
        Some(failure) => {
            // The two a user can do something about are named.
            let plain = match failure.code {
                ErrorCode::DiskFull => "the disk is full, ",
                ErrorCode::SystemIoFailure => "the disk could not be read or written, ",
                _ => "",
            };
            format!("{plain}sqlite result code {}", failure.extended_code)
        }
        None => "sqlite driver error".to_owned(),
    };
    Error::wrap(Code::Internal, what, cause)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_disk_and_a_failing_one_are_named() {
        let said = |code| db_error("write", rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)).to_string();
        assert!(said(13).contains("the disk is full, sqlite result code 13"), "{}", said(13));
        assert!(said(778).contains("the disk could not be read or written, sqlite result code 778"), "{}", said(778));
        assert!(said(5).ends_with(": sqlite result code 5"), "{}", said(5));
    }
}
