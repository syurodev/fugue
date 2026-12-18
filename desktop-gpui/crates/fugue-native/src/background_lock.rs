//! The background marker and the single-owner lock, ported from `desktop/src/main/background.ts` (which mirrors
//! `pkg/client/background_unix.go`). `background.enabled` is a 0600 regular file whose presence turns background
//! mode on. `background.lock` is a 0600 file holding `{"pid":N}`: one live process owns it, a lock left by a dead
//! pid is taken over. Both are opened without following a link and judged by the opened object.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::error::StartError;
use super::private::{check_private, create_new_private, ensure_private_dir, open_nofollow_read, uid as my_uid, S_IFLNK, S_IFMT};

const ENABLED_FILE: &str = "background.enabled";
const LOCK_FILE: &str = "background.lock";
const LOCK_ATTEMPTS: u32 = 4;
const MAX_LOCK_BYTES: u64 = 4096;

#[derive(Debug, PartialEq, Eq)]
pub enum LockError {
    /// Another live process owns the lease.
    Owned,
    /// A trust check failed.
    Untrusted(StartError),
}

#[derive(Serialize, Deserialize)]
struct Holder {
    pid: Option<i64>,
}

/// Whether the marker exists. Absent is `false`; a marker that is not a private regular file is an error.
pub fn is_background_enabled(data_dir: &Path, uid: u32) -> Result<bool, StartError> {
    ensure_private_dir(data_dir, uid)?;
    let marker = data_dir.join(ENABLED_FILE);
    match open_nofollow_read(&marker)? {
        None => Ok(false),
        Some(file) => {
            let meta = file.metadata().map_err(|_| StartError::Untrusted(format!("{} cannot be inspected", marker.display())))?;
            check_private(&meta, uid, false, &marker)?;
            Ok(true)
        }
    }
}

/// Creates or removes the marker. Removing refuses a link.
pub fn set_enabled(data_dir: &Path, enabled: bool, uid: u32) -> Result<(), StartError> {
    ensure_private_dir(data_dir, uid)?;
    let marker = data_dir.join(ENABLED_FILE);
    if !enabled {
        match fs::symlink_metadata(&marker) {
            Ok(meta) if meta.file_type().is_symlink() || std::os::unix::fs::MetadataExt::mode(&meta) & S_IFMT == S_IFLNK => {
                return Err(StartError::Untrusted(format!("{} is a symlink", marker.display())));
            }
            Ok(_) => fs::remove_file(&marker).map_err(|e| StartError::Untrusted(format!("{} ({})", marker.display(), e.kind())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(StartError::Untrusted(format!("{} ({})", marker.display(), e.kind()))),
        }
        return Ok(());
    }
    match create_new_private(&marker) {
        Ok(file) => {
            let meta = file.metadata().map_err(|_| StartError::Untrusted(format!("{} cannot be inspected", marker.display())))?;
            check_private(&meta, uid, false, &marker)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => is_background_enabled(data_dir, uid).map(drop),
        Err(e) => Err(StartError::Untrusted(format!("{} ({})", marker.display(), e.kind()))),
    }
}

/// The pid in the lock, when the file is a private regular file that holds one. `Err` when it is not private.
fn read_holder(path: &Path, uid: u32) -> Result<Option<Option<i64>>, StartError> {
    let Some(file) = open_nofollow_read(path)? else { return Ok(None) };
    let meta = file.metadata().map_err(|_| StartError::Untrusted(format!("{} cannot be inspected", path.display())))?;
    check_private(&meta, uid, false, path)?;
    let mut text = Vec::new();
    // A lock with garbage in it is stale, not hostile: it is replaced.
    let read = file.take(MAX_LOCK_BYTES).read_to_end(&mut text);
    let pid = read.ok().and_then(|_| serde_json::from_slice::<Holder>(&text).ok()).and_then(|h| h.pid);
    Ok(Some(pid))
}

pub fn pid_alive(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) else { return false };
    match rustix::process::test_kill_process(pid) {
        Ok(()) => true,
        Err(err) => err == rustix::io::Errno::PERM,
    }
}

/// The lease lock. Dropping it removes the file if it still names this process.
pub struct BackgroundLock {
    path: PathBuf,
    pid: i64,
    uid: u32,
}

impl Drop for BackgroundLock {
    fn drop(&mut self) {
        if let Ok(Some(Some(holder))) = read_holder(&self.path, self.uid) {
            if holder == self.pid {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

/// Writes the lock body to a temporary private file in the same directory and links it to `path`, which fails if
/// `path` exists. A reader therefore never sees a lock that is created but still empty. `Owned` means the lock exists.
fn publish_lock(data_dir: &Path, path: &Path, uid: u32, pid: i64) -> Result<(), LockError> {
    let temp = data_dir.join(format!(".background.lock.{pid}.{}", uuid::Uuid::new_v4().simple()));
    let untrusted = |e: std::io::Error| LockError::Untrusted(StartError::Untrusted(format!("{} ({})", temp.display(), e.kind())));
    let mut file = create_new_private(&temp).map_err(untrusted)?;
    let result = (|| {
        let meta = file.metadata().map_err(untrusted)?;
        check_private(&meta, uid, false, &temp).map_err(LockError::Untrusted)?;
        let body = serde_json::to_vec(&Holder { pid: Some(pid) }).map_err(|_| LockError::Owned)?;
        file.write_all(&body).map_err(untrusted)?;
        match fs::hard_link(&temp, path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(LockError::Owned),
            Err(e) => Err(untrusted(e)),
        }
    })();
    let _ = fs::remove_file(&temp);
    result
}

/// Acquires the lock as `pid`, taking over one left by a dead pid. `is_alive` is `pid_alive` outside tests.
pub fn acquire_with(data_dir: &Path, uid: u32, pid: i64, is_alive: &dyn Fn(i64) -> bool) -> Result<BackgroundLock, LockError> {
    ensure_private_dir(data_dir, uid).map_err(LockError::Untrusted)?;
    let path = data_dir.join(LOCK_FILE);
    for _ in 0..LOCK_ATTEMPTS {
        match publish_lock(data_dir, &path, uid, pid) {
            Ok(()) => return Ok(BackgroundLock { path, pid, uid }),
            Err(LockError::Owned) => {}
            Err(other) => return Err(other),
        }
        match read_holder(&path, uid).map_err(LockError::Untrusted)? {
            None => continue,
            Some(Some(holder)) if holder != pid && is_alive(holder) => return Err(LockError::Owned),
            Some(_) => match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(LockError::Untrusted(StartError::Untrusted(format!("{} ({})", path.display(), e.kind())))),
            },
        }
    }
    Err(LockError::Owned)
}

/// Acquires the lock for this process.
pub fn try_acquire_lock(data_dir: &Path) -> Result<BackgroundLock, LockError> {
    acquire_with(data_dir, my_uid(), i64::from(std::process::id()), &pid_alive)
}

#[cfg(test)]
#[path = "background_lock_tests.rs"]
mod tests;
