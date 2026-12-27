//! The way back: a copy takes the place of the database, with no host running.
//!
//! A host of either kind that starts at any moment of a restore finds a database: the old one
//! until the copy takes its name, in one rename, and the copy from then on. Before that rename
//! the old database is given a second name under `backups/.replacing`, which becomes
//! `replaced-<number>-by-restore` after it. Nothing under such a name is ever removed here.
//!
//! A restore that fails is cleaned up at once. One that is stopped is finished or undone by the
//! next start of a Rust host or the next restore: undone while the old database still has the
//! name, finished once it has not. A Go host does neither; it opens whichever database has the
//! name.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::{Code, Error};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, OpenFlags};

use super::{check, copy_database, entries, files, next_entry, open_copy, room_for, same_host, FreeSpace};
use super::{BACKUPS_DIR, PARTIAL, PREFIX, SIDECARS};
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
/// How long another program that reads or writes the database is waited for.
const BUSY_WAIT: Duration = Duration::from_millis(500);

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
    restore_on(data_dir, name, &files::free_space)
}

/// [`restore_backup`] on a disk that has `free` bytes.
pub(crate) fn restore_on(data_dir: &Path, name: &str, free: FreeSpace<'_>) -> Result<Option<String>, Error> {
    let lock = hold(data_dir)?;
    let dir = lock.data_dir();
    put_back(dir, name, free, &|_| false).inspect_err(|_| {
        // What the failed restore half did is not left for the next start. What cannot be
        // cleaned up now is, and the first error is the one to tell.
        let _left = recover(dir, &|_| {});
    })
}

/// A restore that ends between two of its changes, with nothing cleaned up, as a kill ends it.
#[cfg(test)]
pub(crate) fn restore_stopping(data_dir: &Path, name: &str, stopped: &dyn Fn(Step) -> bool) -> Result<Option<String>, Error> {
    let lock = hold(data_dir)?;
    put_back(lock.data_dir(), name, &files::free_space, stopped)
}

/// Takes the data directory lock and clears up after an earlier restore.
fn hold(data_dir: &Path) -> Result<DirLock, Error> {
    // The lock would create it, and a mistyped SYNX_FUGUE_DATA_DIR would leave a directory behind.
    if !data_dir.is_dir() {
        return Err(Error::new(Code::NotFound, format!("there is no data directory at {}", data_dir.display())));
    }
    let lock = DirLock::acquire(data_dir)?;
    clear_up(lock.data_dir(), &|_| {}, true)?;
    Ok(lock)
}

fn put_back(dir: &Path, name: &str, free: FreeSpace<'_>, stopped: &dyn Fn(Step) -> bool) -> Result<Option<String>, Error> {
    // Only a name the list gives, so that no path is taken from the caller.
    if !list_backups(dir)?.iter().any(|known| known.name == name) {
        return Err(Error::new(Code::NotFound, "there is no backup of that name"));
    }
    let copy = dir.join(BACKUPS_DIR).join(name);
    let database = copy.join(DB_FILE_NAME);
    check_restorable(&database)?;
    room_for(dir, files::size(&database)?, free)?;
    // What would fail once the database is replaced fails before anything changes.
    files::check_accepted_targets(&copy, dir)?;
    let step = |step| match stopped(step) {
        true => Err(Error::new(Code::Internal, format!("stopped after {step:?}"))),
        false => Ok(()),
    };

    let current = dir.join(DB_FILE_NAME);
    settle(&current)?;
    let staged = dir.join(STAGED);
    copy_database(&open_copy(&database)?, &staged)?;
    step(Step::Staged)?;
    let keeping = keep_replaced(dir, name)?;
    step(Step::Kept)?;
    // What is left belongs to the database being replaced, and is kept with it: SQLite would
    // play it into the restored one.
    for side in SIDECARS {
        files::remove_file(&dir.join(format!("{DB_FILE_NAME}{side}")))?;
    }
    step(Step::Cleared)?;
    // This one rename must stay the only step that takes or gives the name `fugue.db`: at no
    // moment is the directory without a database, where a host would make an empty one.
    files::rename(&staged, &current)?;
    step(Step::Renamed)?;
    put_accepted(&copy, name, dir)?;
    step(Step::Accepted)?;
    end_record(&dir.join(BACKUPS_DIR), &keeping)
}

/// Whether a restore has not ended: what it was replacing is not listed yet.
pub fn restore_unfinished(data_dir: &Path) -> bool {
    let keeping = data_dir.join(BACKUPS_DIR).join(REPLACING);
    keeping.join(DB_FILE_NAME).exists() || keeping.join(FROM).exists()
}

/// Removes what a copy or a restore that was stopped left half done, and finishes a restore that
/// was stopped once the copy had the database's name. Under the data directory lock, before the
/// database is opened. What it gives up of a restore it says to `say`. When it cannot tell whether
/// a restore still has something to finish, it fails and leaves the record for the next time.
pub(crate) fn recover(dir: &Path, say: &dyn Fn(&str)) -> Result<(), Error> {
    clear_up(dir, say, false)
}

/// [`recover`]. With `restoring`, a restore follows, which puts its own configurations back: what
/// cannot be told is given up then, so that no record keeps a restore from a database it may be
/// there to repair.
fn clear_up(dir: &Path, say: &dyn Fn(&str), restoring: bool) -> Result<(), Error> {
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
    let current = dir.join(DB_FILE_NAME);
    if held.exists() && files::same_file(&held, &current)? {
        // The copy never took the name: this is a second name of the database in use. It gets
        // back what was taken from beside it, and the second name goes.
        for side in SIDECARS {
            let file = format!("{DB_FILE_NAME}{side}");
            if !dir.join(&file).exists() {
                files::link(&keeping.join(&file), &dir.join(&file))?;
            }
        }
        files::sync(dir)?;
        return files::remove_tree(&keeping);
    }
    // The copy has the name, or there was no database to hold and only the record is here.
    if let Some(from) = files::read_regular(&keeping.join(FROM))? {
        if let Some(known) = list_backups(dir)?.into_iter().find(|known| known.name.as_bytes() == from) {
            let copy = backups.join(&known.name);
            let name = &known.name;
            let untouched = match same_host(&current, &copy.join(DB_FILE_NAME)) {
                Err(_) if restoring => false,
                told => told.map_err(|err| {
                    let said = format!(
                        "cannot tell whether a stopped restore of the backup {name} still has workspace \
                         configurations to put back: start again, or run restore-backup {name}"
                    );
                    Error::wrap(err.code(), said, err)
                })?,
            };
            // A host that ran since may have accepted a newer configuration.
            if untouched {
                put_accepted(&copy, name, dir)?;
            } else if !held.exists() {
                // Nothing was replaced, so nothing is kept that would show in the list.
                say(&format!(
                    "a restore of the backup {name}, with no database to replace, did not finish and is not taken up \
                     again; run restore-backup {name} to put it back"
                ));
            }
        }
    }
    end_record(&backups, &keeping).map(drop)
}

/// Puts the accepted configurations of the copy `name` back, once its database has the name.
fn put_accepted(copy: &Path, name: &str, dir: &Path) -> Result<(), Error> {
    files::copy_accepted(copy, dir).map_err(|err| {
        let said = format!(
            "the database is already the copy {name}, but its accepted workspace configurations are not back; \
             remove the cause, then run restore-backup {name} again"
        );
        Error::wrap(err.code(), said, err)
    })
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
/// the file alone holds it. A file SQLite takes for no database, or finds damaged, is left as it is
/// with what lies beside it. While a journal or a log with something in it is there, anything else
/// that keeps SQLite from finishing stops the restore: replacing the database would part the two.
/// Without one there is nothing to part, and only another program that uses the database does.
// Not the store: the lock is held and nothing is migrated (`clippy.toml`).
#[allow(clippy::disallowed_methods)]
fn settle(database: &Path) -> Result<(), Error> {
    // SQLite throws away what lies beside a file it takes for no database.
    if !files::starts_as_a_database(database) {
        return Ok(());
    }
    // Asked before SQLite opens the file, which may remove either.
    let mut left = false;
    for side in ["-journal", "-wal"] {
        let mut beside = database.as_os_str().to_owned();
        beside.push(side);
        left |= files::size(Path::new(&beside))? > 0;
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let done = Connection::open_with_flags(database, flags).and_then(|db| {
        db.busy_timeout(BUSY_WAIT)?;
        // Nor may closing it throw away a log that could not be read.
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        // The exclusive transaction also finds another program that is reading or writing.
        ["PRAGMA journal_mode=DELETE", "BEGIN EXCLUSIVE", "COMMIT"].iter().try_for_each(|sql| db.execute_batch(sql))
    });
    let Err(err) = done else { return Ok(()) };
    match err.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => Ok(()),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
            Err(Error::new(Code::FailedPrecondition, "another program has the database open: close it, then restore again"))
        }
        _ if !left => Ok(()),
        _ => Err(db_error("finish what was left beside the database in use", err)),
    }
}

/// Records under `backups/.replacing` that the copy `from` is about to take the database's name. A
/// database there is gets a second name beside the record first, with what is beside it and the
/// accepted copies.
fn keep_replaced(dir: &Path, from: &str) -> Result<PathBuf, Error> {
    let database = dir.join(DB_FILE_NAME);
    let keeping = dir.join(BACKUPS_DIR).join(REPLACING);
    files::private_dir(&keeping)?;
    if database.exists() {
        files::link(&database, &keeping.join(DB_FILE_NAME))?;
        for side in SIDECARS {
            let file = format!("{DB_FILE_NAME}{side}");
            files::link(&dir.join(&file), &keeping.join(&file))?;
        }
        files::copy_accepted(dir, &keeping)?;
    }
    files::replace(&keeping.join(FROM), from.as_bytes())?;
    files::sync(&keeping)?;
    Ok(keeping)
}

/// Ends the record of a restore: what it replaced gets its name, and a record of a restore that
/// had nothing to replace goes.
fn end_record(backups: &Path, keeping: &Path) -> Result<Option<String>, Error> {
    if !keeping.join(DB_FILE_NAME).exists() {
        return files::remove_tree(keeping).map(|()| None);
    }
    name_kept(backups, keeping).map(Some)
}

/// Names what was replaced `replaced-<number>-by-restore`.
fn name_kept(backups: &Path, keeping: &Path) -> Result<String, Error> {
    files::remove_file(&keeping.join(FROM))?;
    let kept = next_entry(backups, REPLACED, "by-restore")?;
    files::rename(keeping, &kept)?;
    let name = kept.file_name().and_then(|name| name.to_str());
    name.map(str::to_owned).ok_or_else(|| Error::new(Code::Internal, "the kept database has no name"))
}
