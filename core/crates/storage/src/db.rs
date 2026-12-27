//! Opening `fugue.db` with the durability settings the Go host uses, verified.

use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use rusqlite::limits::Limit;
use rusqlite::{Connection, OpenFlags};

use crate::datadir::{identity, DataDir};
use crate::error::db_error;
use crate::DB_FILE_NAME;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// `PRAGMA synchronous` of `FULL`.
const SYNCHRONOUS_FULL: i64 = 2;

/// Opens the database of `dir`, which the caller has locked. `before_write` sees it before
/// anything of it is changed: the settings and the migrations come after.
// The one place the database of the data directory is opened (`clippy.toml`).
#[allow(clippy::disallowed_methods)]
pub(crate) fn open(dir: &DataDir, before_write: impl FnOnce(&Connection) -> Result<(), Error>) -> Result<Connection, Error> {
    // The descriptor is closed here, before SQLite takes its own locks on the file.
    let (_, checked) = dir.open_private_file(DB_FILE_NAME)?;
    // A leftover journal is replayed into the database, so it gets the same checks.
    dir.inspect("fugue.db-journal")?;
    dir.inspect("fugue.db-wal")?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_EXRESCODE;
    let conn = Connection::open_with_flags(dir.path().join(DB_FILE_NAME), flags).map_err(|err| db_error("open the database", err))?;
    // SQLite opened by path: the path must still name the file that was checked. It is resolved
    // again from the root, so a directory swapped for another shows. A swap that is undone before
    // this look still passes: only a descriptor SQLite opened from would rule that out.
    if dir.identity_by_path(DB_FILE_NAME)? != identity(&checked) {
        return Err(Error::new(Code::FailedPrecondition, "the database file was replaced while it was opened"));
    }
    before_write(&conn)?;
    configure(&conn)?;
    verify(&conn)?;
    Ok(conn)
}

/// A database of its own in memory, for work that must not hold the host's database thread. It has
/// no file, so there is nothing to check or to lock, and nothing of the host's database is in it.
// Beside `open`, the only other place a connection is made (`clippy.toml`).
#[allow(clippy::disallowed_methods)]
pub fn scratch() -> Result<Connection, Error> {
    let conn = Connection::open_in_memory().map_err(|err| db_error("open a scratch database", err))?;
    // No statement on it reaches a file, the host's database least of all.
    conn.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0).map_err(|err| db_error("limit a scratch database", err))?;
    Ok(conn)
}

fn configure(conn: &Connection) -> Result<(), Error> {
    conn.busy_timeout(BUSY_TIMEOUT).map_err(|err| db_error("set the busy timeout", err))?;
    conn.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")
        .map_err(|err| db_error("configure the database", err))
}

/// Fails closed unless the connection reports exactly the settings [`configure`] asked for.
pub(crate) fn verify(conn: &Connection) -> Result<(), Error> {
    let journal: String = read(conn, "PRAGMA journal_mode")?;
    let synchronous: i64 = read(conn, "PRAGMA synchronous")?;
    let foreign_keys: i64 = read(conn, "PRAGMA foreign_keys")?;
    let busy_timeout: i64 = read(conn, "PRAGMA busy_timeout")?;
    let wrong = if !journal.eq_ignore_ascii_case("delete") {
        "journal_mode must be DELETE"
    } else if synchronous != SYNCHRONOUS_FULL {
        "synchronous must be FULL"
    } else if foreign_keys != 1 {
        "foreign_keys must be ON"
    } else if u128::try_from(busy_timeout).ok() != Some(BUSY_TIMEOUT.as_millis()) {
        "busy_timeout must be 5000"
    } else {
        return Ok(());
    };
    Err(Error::new(Code::FailedPrecondition, format!("sqlite {wrong}")))
}

fn read<T: rusqlite::types::FromSql>(conn: &Connection, pragma: &'static str) -> Result<T, Error> {
    conn.query_row(pragma, [], |row| row.get(0)).map_err(|err| db_error("read a database setting", err))
}
