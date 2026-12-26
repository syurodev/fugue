//! The way back: a copy takes the place of the database, with no host running.
//!
//! A host of either kind that starts at any moment of a restore finds a database: the old one
//! until the copy takes its name, in one rename, and the copy from then on. Before that rename
//! the old database is given a second name under `backups/.replacing`, which becomes
//! `replaced-<number>-by-restore` after it. Nothing under such a name is ever removed here.
//!
//! A restore that is stopped is finished or undone by the next start of a Rust host or the next
//! restore: undone while the old database still has the name, finished once it has not. A Go host
//! does neither; it opens whichever database has the name.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};

use super::{check, copy_database, entries, files, next_entry, open_copy, BACKUPS_DIR, PARTIAL, PREFIX, SIDECARS};
use crate::error::db_error;
use crate::lock::DirLock;
use crate::DB_FILE_NAME;

/// What a restore replaced is kept under this prefix.
const REPLACED: &str = "replaced-";
/// The name it has while the restore runs.
const REPLACING: &str = ".replacing";
/// In it, the name of the copy being put back.
const FROM: &str = "from";
/// The name under which a restore builds the database it then puts in place.
const STAGED: &str = "fugue.db.restoring";

/// One copy of the database under `backups`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub name: String,
    /// When the copy was made.
    pub made: SystemTime,
    /// The size of its database.
    pub bytes: u64,
}

/// The points between two changes of a restore, at which a test ends it as a kill would.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Staged,
    Kept,
    Cleared,
    Renamed,
    Accepted,
}

/// The copies of `data_dir`: those taken before a Rust host wrote, then what restores replaced,
/// each oldest first. Nothing is created.
pub fn list_backups(data_dir: &Path) -> Result<Vec<Backup>, Error> {
    let backups = data_dir.join(BACKUPS_DIR);
    let mut found = Vec::new();
    for prefix in [PREFIX, REPLACED] {
        for (_, name) in entries(&backups, prefix)? {
            let made = files::modified(&backups.join(&name))?;
            let bytes = files::size(&backups.join(&name).join(DB_FILE_NAME))?;
            found.push(Backup { name, made, bytes });
        }
    }
    Ok(found)
}

/// Puts the copy `name` back: its database takes the place of `fugue.db`, and its accepted
/// configuration copies the place of those of the same workspaces. It takes the data directory
/// lock, so it fails while a host of either kind runs. Returns the name under which what it
/// replaced is kept, unless there was no database to keep.
pub fn restore_backup(data_dir: &Path, name: &str) -> Result<Option<String>, Error> {
    restore_stopping(data_dir, name, &|_| false)
}

pub(crate) fn restore_stopping(data_dir: &Path, name: &str, stopped: &dyn Fn(Step) -> bool) -> Result<Option<String>, Error> {
    // The lock would create it, and a mistyped SYNX_FUGUE_DATA_DIR would leave a directory behind.
    if !data_dir.is_dir() {
        return Err(Error::new(Code::NotFound, format!("there is no data directory at {}", data_dir.display())));
    }
    let lock = DirLock::acquire(data_dir)?;
    let dir = lock.data_dir();
    recover(dir)?;
    // Only a name the list gives, so that no path is taken from the caller.
    if !list_backups(dir)?.iter().any(|known| known.name == name) {
        return Err(Error::new(Code::NotFound, "there is no backup of that name"));
    }
    let copy = dir.join(BACKUPS_DIR).join(name);
    let database = copy.join(DB_FILE_NAME);
    check_restorable(&database)?;
    let step = |step| match stopped(step) {
        true => Err(Error::new(Code::Internal, format!("stopped after {step:?}"))),
        false => Ok(()),
    };

    let staged = dir.join(STAGED);
    copy_database(&open_copy(&database)?, &staged)?;
    step(Step::Staged)?;
    let current = dir.join(DB_FILE_NAME);
    settle(&current);
    let kept = keep_replaced(dir, name)?;
    step(Step::Kept)?;
    // What is left belongs to the database being replaced, and is kept with it: SQLite would
    // play it into the restored one.
    for side in SIDECARS {
        files::remove_file(&dir.join(format!("{DB_FILE_NAME}{side}")))?;
    }
    step(Step::Cleared)?;
    files::rename(&staged, &current)?;
    step(Step::Renamed)?;
    files::copy_accepted(&copy, dir)?;
    step(Step::Accepted)?;
    kept.map(|keeping| name_kept(&dir.join(BACKUPS_DIR), &keeping)).transpose()
}

/// Removes what a copy or a restore that was stopped left half done, and finishes a restore that
/// was stopped once the copy had the database's name. Under the data directory lock, before the
/// database is opened.
pub(crate) fn recover(dir: &Path) -> Result<(), Error> {
    for side in [""].iter().chain(&SIDECARS) {
        files::remove_file(&dir.join(format!("{STAGED}{side}")))?;
    }
    let backups = dir.join(BACKUPS_DIR);
    // A link or a file under this name is refused by what needs the directory.
    if !fs::symlink_metadata(&backups).is_ok_and(|found| found.is_dir()) {
        return Ok(());
    }
    files::remove_tree(&backups.join(PARTIAL))?;
    let keeping = backups.join(REPLACING);
    let held = keeping.join(DB_FILE_NAME);
    if !held.exists() {
        // Stopped before it held anything.
        return files::remove_tree(&keeping);
    }
    let current = dir.join(DB_FILE_NAME);
    if files::same_file(&held, &current)? {
        // The copy never took the name: this is a second name of the database in use. A log
        // that only it still has is kept.
        let lost = |side: &&str| {
            let file = format!("{DB_FILE_NAME}{side}");
            keeping.join(&file).exists() && !dir.join(file).exists()
        };
        if !SIDECARS.iter().any(lost) {
            return files::remove_tree(&keeping);
        }
    } else if let Some(from) = files::read_regular(&keeping.join(FROM))? {
        if let Some(known) = list_backups(dir)?.into_iter().find(|known| known.name.as_bytes() == from) {
            files::copy_accepted(&backups.join(known.name), dir)?;
        }
    }
    name_kept(&backups, &keeping).map(drop)
}

/// A whole database of a Fugue host, and not an empty file or another program's.
fn check_restorable(database: &Path) -> Result<(), Error> {
    check(database)?;
    let failed = |err| db_error("read the backup", err);
    let db = open_copy(database)?;
    let count = |sql: &str| db.query_row(sql, [], |row| row.get::<_, i64>(0)).map_err(failed);
    let tables = count("SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name IN ('schema_migrations', 'exec_host')")?;
    if tables != 2 || count("SELECT count(*) FROM exec_host WHERE singleton = 1")? != 1 {
        return Err(Error::new(Code::FailedPrecondition, "the backup is not a database of a Fugue host"));
    }
    Ok(())
}

/// Lets SQLite finish what an earlier host left beside the database, a journal or a log, so that
/// the file alone holds it. What SQLite cannot read is left as it is, with what lies beside it.
// Not the store: the lock is held and nothing is migrated (`clippy.toml`).
#[allow(clippy::disallowed_methods)]
fn settle(database: &Path) {
    // SQLite throws away what lies beside a file it takes for no database.
    if !files::starts_as_a_database(database) {
        return;
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let Ok(db) = Connection::open_with_flags(database, flags) else { return };
    // Nor may closing it throw away a log that could not be read.
    if db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true).is_err() {
        return;
    }
    for sql in ["PRAGMA journal_mode=DELETE", "SELECT count(*) FROM sqlite_schema"] {
        let _as_it_is = db.query_row(sql, [], |_| Ok(()));
    }
    let _closed = db.close();
}

/// Gives the database about to be replaced a second name under `backups/.replacing`, with what
/// is beside it and the accepted copies. `None` when there is no database.
fn keep_replaced(dir: &Path, from: &str) -> Result<Option<PathBuf>, Error> {
    let database = dir.join(DB_FILE_NAME);
    if !database.exists() {
        return Ok(None);
    }
    let keeping = dir.join(BACKUPS_DIR).join(REPLACING);
    files::private_dir(&keeping)?;
    files::link(&database, &keeping.join(DB_FILE_NAME))?;
    for side in SIDECARS {
        let file = format!("{DB_FILE_NAME}{side}");
        files::link(&dir.join(&file), &keeping.join(&file))?;
    }
    files::copy_accepted(dir, &keeping)?;
    files::replace(&keeping.join(FROM), from.as_bytes())?;
    files::sync(&keeping)?;
    Ok(Some(keeping))
}

/// Names what was replaced `replaced-<number>-by-restore`.
fn name_kept(backups: &Path, keeping: &Path) -> Result<String, Error> {
    files::remove_file(&keeping.join(FROM))?;
    let kept = next_entry(backups, REPLACED, "by-restore")?;
    files::rename(keeping, &kept)?;
    let name = kept.file_name().and_then(|name| name.to_str());
    name.map(str::to_owned).ok_or_else(|| Error::new(Code::Internal, "the kept database has no name"))
}
