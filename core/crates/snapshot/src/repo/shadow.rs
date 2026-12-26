//! Care of the shadow directory itself: what a killed git left, and the lock a removal of objects
//! holds so that an orphaned one cannot work beside a new host.

use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use rustix::fs::{flock, FlockOperation};

use crate::error::{self, Result};

const LOCK_FILE: &str = "fugue-lock";

/// Held while objects may be removed. It is a lock of the open file, so a git that is handed the
/// file keeps it until it ends.
pub(crate) struct RemovalLock(File);

impl RemovalLock {
    pub(crate) fn take(git_dir: &Path) -> Result<Option<Self>> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false).mode(0o600);
        let file = match options.open(git_dir.join(LOCK_FILE)) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(error::io("open the clean-up lock", &err)),
        };
        flock(&file, FlockOperation::NonBlockingLockExclusive)
            .map_err(|_| error::unavailable("an earlier clean-up still works on the shadow repository"))?;
        Ok(Some(Self(file)))
    }

    /// The file to hand to the process that removes objects; this keeps the lock as well.
    pub(crate) fn share(&self) -> Result<File> {
        self.0.try_clone().map_err(|err| error::io("share the clean-up lock", &err))
    }
}

impl Drop for RemovalLock {
    fn drop(&mut self) {
        // Released by hand, as a process being started may hold a copy of the file for a moment.
        // A failure leaves it to the close.
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

fn temporary(name: &[u8]) -> bool {
    name.starts_with(b"tmp_") || name.starts_with(b".tmp-")
}

fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.filter_map(std::result::Result::ok) {
        if temporary(entry.file_name().as_bytes()) && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            // One that stays is tried again after the next kill.
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Removes the reports `fast-import` writes when it stops, which hold the commands it was given.
fn crash_reports(git_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(git_dir) else { return };
    for entry in entries.filter_map(std::result::Result::ok) {
        if entry.file_name().as_bytes().starts_with(b"fast_import_crash_") {
            // One that stays is tried again after the next kill.
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Removes the packs and objects a git that was killed did not finish.
pub(crate) fn remove_temporaries(git_dir: &Path) {
    crash_reports(git_dir);
    let objects = git_dir.join("objects");
    let Ok(entries) = std::fs::read_dir(&objects) else { return };
    sweep(&objects);
    for entry in entries.filter_map(std::result::Result::ok) {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            sweep(&entry.path());
        }
    }
}
