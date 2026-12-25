//! The exclusive lock on `<data_dir>/fugue.lock`, the same `flock` the Go host takes, so only one
//! host of either kind owns a data directory.

use std::fmt;
use std::fs::{File, TryLockError};
use std::path::Path;

use fugue_platform::errcode::{Code, Error};

use crate::datadir::DataDir;

/// The lock file name the Go host uses.
pub const LOCK_FILE_NAME: &str = "fugue.lock";

/// The cause of the error [`DirLock::acquire`] returns when another holder has the lock.
#[derive(Debug, Clone, Copy)]
pub struct DataDirLocked;

impl fmt::Display for DataDirLocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("data directory is locked by another host process")
    }
}

impl std::error::Error for DataDirLocked {}

/// Holds the lock until dropped. The lock file is never unlinked.
pub struct DirLock {
    dir: DataDir,
    file: File,
}

impl DirLock {
    /// Checks `data_dir` (created with mode `0700` when missing, then it must be a local directory
    /// of this user with that mode, reached through any symlinks) and takes the lock without
    /// waiting. A held lock is `failed_precondition` caused by [`DataDirLocked`].
    pub fn acquire(data_dir: &Path) -> Result<Self, Error> {
        Self::lock(DataDir::open(data_dir)?)
    }

    pub(crate) fn lock(dir: DataDir) -> Result<Self, Error> {
        let path = dir.path().join(LOCK_FILE_NAME);
        let (fd, _) = dir.open_private_file(LOCK_FILE_NAME)?;
        let file = File::from(fd);
        match file.try_lock() {
            Ok(()) => Ok(Self { dir, file }),
            Err(TryLockError::WouldBlock) => {
                let message = format!("data directory {} is already locked", dir.path().display());
                Err(Error::wrap(Code::FailedPrecondition, message, DataDirLocked))
            }
            Err(TryLockError::Error(err)) => Err(Error::wrap(Code::Internal, format!("lock {}", path.display()), err)),
        }
    }

    /// The canonical data directory the lock protects.
    pub fn data_dir(&self) -> &Path {
        self.dir.path()
    }

    pub(crate) fn dir(&self) -> &DataDir {
        &self.dir
    }
}

impl Drop for DirLock {
    fn drop(&mut self) {
        // Closing the file releases the lock too; a child process that inherited it would not.
        let _ = self.file.unlock();
    }
}
