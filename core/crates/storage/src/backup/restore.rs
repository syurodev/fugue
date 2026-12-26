//! The way back: a copy takes the place of the database, with no host running.

use std::path::Path;

use fugue_platform::errcode::{Code, Error};

use super::{check, copy_database, entries, files, next_entry, open_copy, BACKUPS_DIR, KEPT_NEWEST, PREFIX};
use crate::lock::DirLock;
use crate::DB_FILE_NAME;

/// What a restore replaced is kept under this prefix.
const REPLACED: &str = "replaced-";
/// The files SQLite keeps beside a database.
const SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];

/// The names of the copies of `data_dir`, oldest first.
pub fn list_backups(data_dir: &Path) -> Result<Vec<String>, Error> {
    Ok(entries(&data_dir.join(BACKUPS_DIR), PREFIX)?.into_iter().map(|(_, name)| name).collect())
}

/// Puts the copy `name` back: its database takes the place of `fugue.db`, and its accepted
/// configuration copies the place of those of the same workspaces. It takes the data directory
/// lock, so it fails while a host of either kind runs. What it replaces is kept under
/// `backups/replaced-<number>-by-restore`; the two newest of those stay.
pub fn restore_backup(data_dir: &Path, name: &str) -> Result<(), Error> {
    let lock = DirLock::acquire(data_dir)?;
    let dir = lock.data_dir();
    // Only a name the list gives, so that no path is taken from the caller.
    if !list_backups(dir)?.iter().any(|known| known == name) {
        return Err(Error::new(Code::NotFound, "there is no backup of that name"));
    }
    let copy = dir.join(BACKUPS_DIR).join(name);
    let database = copy.join(DB_FILE_NAME);
    check(&database)?;
    keep_replaced(dir)?;
    // Before the database: the step that a directory with other modes can refuse.
    files::copy_accepted(&copy, dir)?;

    let staged = dir.join(format!("{DB_FILE_NAME}.restoring"));
    files::remove_file(&staged)?;
    copy_database(&open_copy(&database)?, &staged)?;
    // They belong to the database being replaced: SQLite would play them into the restored one.
    for side in SIDECARS {
        files::remove_file(&dir.join(format!("{DB_FILE_NAME}{side}")))?;
    }
    files::rename(&staged, &dir.join(DB_FILE_NAME))
}

/// The files as they are, not read through SQLite: a damaged database is a reason to restore.
fn keep_replaced(dir: &Path) -> Result<(), Error> {
    let backups = dir.join(BACKUPS_DIR);
    let kept = next_entry(&backups, REPLACED, "by-restore")?;
    files::private_dir(&kept)?;
    files::copy_raw(&dir.join(DB_FILE_NAME), &kept.join(DB_FILE_NAME))?;
    for side in SIDECARS {
        let file = format!("{DB_FILE_NAME}{side}");
        files::copy_raw(&dir.join(&file), &kept.join(&file))?;
    }
    files::copy_accepted(dir, &kept)?;
    files::sync(&kept)?;
    let replaced = entries(&backups, REPLACED)?;
    for (_, old) in &replaced[..replaced.len().saturating_sub(KEPT_NEWEST)] {
        files::remove_tree(&backups.join(old))?;
    }
    Ok(())
}
