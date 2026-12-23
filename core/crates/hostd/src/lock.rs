//! Single-instance exclusive lock on `<data_dir>/fugue.lock` using stdlib `File::try_lock()`.

use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Lock file name shared with Go `internal/storage/lock.go`.
pub const LOCK_FILE_NAME: &str = "fugue.lock";
const LOCK_FILE_MODE: u32 = 0o600;

/// Errors returned while acquiring the single-instance data directory lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    AlreadyLocked(PathBuf),
    Io(String),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyLocked(path) => write!(f, "data directory is already locked ({})", path.display()),
            Self::Io(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for LockError {}

/// Holds the OS-backed exclusive flock on `<data_dir>/fugue.lock` until dropped.
///
/// Matches Go `internal/storage/lock.go`: the lock file is never unlinked on release.
pub struct DirLock {
    #[cfg(test)]
    path: PathBuf,
    file: Option<File>,
}

impl DirLock {
    /// Opens `<data_dir>/fugue.lock` (regular file, owned by `expected_uid`, mode `0600`)
    /// and acquires a non-blocking exclusive lock without following symlinks.
    pub fn acquire(data_dir: &Path, expected_uid: u32) -> Result<Self, LockError> {
        let path = data_dir.join(LOCK_FILE_NAME);
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return Err(LockError::Io(format!("lock file {} must be a regular file", path.display())));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(LockError::Io(format!("inspect lock file {}: {err}", path.display()))),
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(LOCK_FILE_MODE)
            .open(&path)
            .map_err(|e| LockError::Io(format!("open lock file {}: {e}", path.display())))?;
        let meta = file.metadata().map_err(|e| LockError::Io(format!("stat lock file {}: {e}", path.display())))?;
        if !meta.file_type().is_file() {
            return Err(LockError::Io(format!("lock file {} is not a regular file", path.display())));
        }
        if meta.uid() != expected_uid {
            return Err(LockError::Io(format!("lock file {} is not owned by the current user", path.display())));
        }
        file.set_permissions(fs::Permissions::from_mode(LOCK_FILE_MODE))
            .map_err(|e| LockError::Io(format!("restrict lock file {}: {e}", path.display())))?;
        match file.try_lock() {
            Ok(()) => Ok(Self {
                #[cfg(test)]
                path,
                file: Some(file),
            }),
            Err(TryLockError::WouldBlock) => Err(LockError::AlreadyLocked(path)),
            Err(TryLockError::Error(e)) => Err(LockError::Io(format!("lock file {}: {e}", path.display()))),
        }
    }

    /// Returns the path of the locked file.
    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for DirLock {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            let _ = file.unlock();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir() -> PathBuf {
        let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fugue-hostd-lock-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn acquires_rejects_second_holder_and_releases_on_drop() {
        let dir = temp_dir();
        let uid = fugue_rpc::current_euid().unwrap();
        let first = DirLock::acquire(&dir, uid).unwrap();
        let meta = fs::metadata(first.path()).unwrap();
        assert_eq!(meta.mode() & 0o7777, LOCK_FILE_MODE);

        let err = DirLock::acquire(&dir, uid).err().unwrap();
        assert!(matches!(err, LockError::AlreadyLocked(_)));

        drop(first);
        let second = DirLock::acquire(&dir, uid).unwrap();
        assert!(second.path().exists());
        drop(second);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_symlink_without_modifying_target() {
        let dir = temp_dir();
        let uid = fugue_rpc::current_euid().unwrap();
        let target = dir.join("target.txt");
        fs::write(&target, b"keep").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&target, dir.join(LOCK_FILE_NAME)).unwrap();

        let err = DirLock::acquire(&dir, uid).err().unwrap();
        assert!(matches!(err, LockError::Io(_)));
        assert_eq!(fs::metadata(&target).unwrap().mode() & 0o7777, 0o644);

        let _ = fs::remove_dir_all(&dir);
    }
}
