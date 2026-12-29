//! Opening `fugue.db` with the durability settings, verified: a write-ahead log and
//! `synchronous=FULL`, so that a commit that returned is on the disk. Where no write-ahead log can
//! be had, the rollback journal and `synchronous=FULL`, which is as durable and writes more.
//! `secure_delete=ON` on either: what is removed or replaced is zeroed in the database's pages.

use std::cell::Cell;
use std::time::{Duration, Instant};

use fugue_platform::errcode::{Code, Error};
use rusqlite::limits::Limit;
use rusqlite::{Connection, OpenFlags};

use crate::datadir::{identity, DataDir};
use crate::error::db_error;
use crate::DB_FILE_NAME;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// `PRAGMA synchronous` of `FULL`.
const SYNCHRONOUS_FULL: i64 = 2;
/// How long an [`erase_log`] waits for another program's read: the storage thread is held meanwhile,
/// and one change may call it several times.
pub(crate) const ERASE_WAIT: Duration = Duration::from_millis(200);
/// How often at most a log that is owed is tried again between calls.
pub(crate) const RETRY_EVERY: Duration = Duration::from_secs(3);
/// How long a stop waits for another program's read before it leaves the log: well inside what the
/// host gives its store to close.
const STOP_WAIT: Duration = Duration::from_secs(1);
/// The log is folded into the database once it holds this many pages.
const CHECKPOINT_PAGES: u32 = 1000;
/// The log file is cut back to this size when it starts over.
const LOG_SIZE_LIMIT: u32 = 16 << 20;

thread_local! {
    /// When the storage thread last failed to empty the log, while it still has to.
    static LOG_OWED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Opens the database of `dir`, which the caller has locked. `before_write` sees it before
/// anything of it is changed: the settings and the migrations come after.
// The one place the database of the data directory is opened (`clippy.toml`).
#[allow(clippy::disallowed_methods)]
pub(crate) fn open(dir: &DataDir, before_write: impl FnOnce(&Connection) -> Result<(), Error>) -> Result<Connection, Error> {
    // The descriptor is closed here, before SQLite takes its own locks on the file.
    let (_, checked) = dir.open_private_file(DB_FILE_NAME)?;
    // A leftover journal or log is replayed into the database, so it gets the same checks.
    dir.inspect("fugue.db-journal")?;
    dir.restrict_if_present("fugue.db-wal")?;
    dir.restrict_if_present("fugue.db-shm")?;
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
    let failed = |err| db_error("configure the database", err);
    conn.busy_timeout(BUSY_TIMEOUT).map_err(|err| db_error("set the busy timeout", err))?;
    // Not only where something secret is removed: it is one connection, so no removal can be
    // forgotten, and an append frees next to nothing to overwrite.
    let settings = "PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;";
    conn.execute_batch(settings).map_err(failed)?;
    if write_ahead(conn).unwrap_or(false) {
        let bounds = format!("PRAGMA wal_autocheckpoint={CHECKPOINT_PAGES}; PRAGMA journal_size_limit={LOG_SIZE_LIMIT};");
        return conn.execute_batch(&bounds).map_err(failed);
    }
    // The exclusive mode needs no shared memory, so this also leaves a log that cannot be used.
    conn.execute_batch("PRAGMA locking_mode=EXCLUSIVE; PRAGMA journal_mode=DELETE; PRAGMA locking_mode=NORMAL;").map_err(failed)?;
    // The exclusive lock is let go at the next access.
    conn.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(())).map_err(failed)
}

/// Switches to a write-ahead log and uses it once: a file system without the shared memory it
/// needs shows only then. An error, or `false`, when it cannot be had now: another program holds
/// the database, or the file system does not do it.
fn write_ahead(conn: &Connection) -> rusqlite::Result<bool> {
    let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Ok(false);
    }
    conn.execute_batch("BEGIN IMMEDIATE; COMMIT")?;
    Ok(true)
}

/// Whether the database is left on the rollback journal.
pub(crate) fn rolls_back(conn: &Connection) -> bool {
    read::<String>(conn, "PRAGMA journal_mode").is_ok_and(|mode| mode.eq_ignore_ascii_case("delete"))
}

/// Folds the log into the database and empties it, waiting for readers as long as the busy
/// timeout. `false` while something of it is left.
fn empty_log(conn: &Connection) -> bool {
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get::<_, i64>(0)).is_ok_and(|busy| busy == 0)
}

/// Removes from the disk what a committed change removed or overwrote: until the log is emptied,
/// the old pages are still in it, and in the database file. Call it after the commit of whatever
/// must not be found again, such as a wrapped key or a sealed secret.
///
/// `unavailable` while another program reads the database: the change stands, the removal is not
/// done, and the storage thread tries again after a later call, at the stop and at the next
/// start. It waits for that read only briefly, and not at all while the log is already owed.
pub fn erase_log(conn: &Connection) -> Result<(), Error> {
    let wait = if LOG_OWED.get().is_some() { Duration::ZERO } else { ERASE_WAIT };
    match try_empty(conn, wait) {
        true => Ok(()),
        false => Err(Error::new(Code::Unavailable, "what was removed is still in the database's log")),
    }
}

#[cfg(test)]
thread_local! {
    /// The wait the last [`try_empty`] of this thread asked for.
    pub(crate) static LAST_WAIT: Cell<Duration> = const { Cell::new(Duration::MAX) };
}

/// [`empty_log`] with a wait of its own, noting whether the log is still owed.
fn try_empty(conn: &Connection, wait: Duration) -> bool {
    #[cfg(test)]
    LAST_WAIT.set(wait);
    let done = conn.busy_timeout(wait).is_ok() && empty_log(conn);
    // It was set on this connection before.
    let _ = conn.busy_timeout(BUSY_TIMEOUT);
    LOG_OWED.set((!done).then(Instant::now));
    done
}

/// Empties the log before the connection closes; SQLite then removes it, unless another program
/// has the database open.
pub(crate) fn empty_at_stop(conn: &Connection) {
    if conn.busy_timeout(STOP_WAIT).is_ok() {
        // What is left is taken up by the next start.
        let _left = empty_log(conn);
    }
}

/// Tries an [`erase_log`] that is owed again, without waiting for readers and not more often than
/// every [`RETRY_EVERY`].
pub(crate) fn retry_erase(conn: &Connection) {
    if LOG_OWED.get().is_some_and(|tried| tried.elapsed() >= RETRY_EVERY) {
        try_empty(conn, Duration::ZERO);
    }
}

/// Fails closed unless the connection reports exactly the settings [`configure`] asked for.
pub(crate) fn verify(conn: &Connection) -> Result<(), Error> {
    let journal: String = read(conn, "PRAGMA journal_mode")?;
    let synchronous: i64 = read(conn, "PRAGMA synchronous")?;
    let foreign_keys: i64 = read(conn, "PRAGMA foreign_keys")?;
    let busy_timeout: i64 = read(conn, "PRAGMA busy_timeout")?;
    let secure_delete: i64 = read(conn, "PRAGMA secure_delete")?;
    let wrong = if !["wal", "delete"].iter().any(|mode| journal.eq_ignore_ascii_case(mode)) {
        "journal_mode must be WAL or DELETE"
    } else if synchronous != SYNCHRONOUS_FULL {
        "synchronous must be FULL"
    } else if foreign_keys != 1 {
        "foreign_keys must be ON"
    } else if u128::try_from(busy_timeout).ok() != Some(BUSY_TIMEOUT.as_millis()) {
        "busy_timeout must be 5000"
    } else if secure_delete != 1 {
        "secure_delete must be ON"
    } else {
        return Ok(());
    };
    Err(Error::new(Code::FailedPrecondition, format!("sqlite {wrong}")))
}

fn read<T: rusqlite::types::FromSql>(conn: &Connection, pragma: &'static str) -> Result<T, Error> {
    conn.query_row(pragma, [], |row| row.get(0)).map_err(|err| db_error("read a database setting", err))
}
