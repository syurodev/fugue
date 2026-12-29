//! The private host log, ported from `openHostLog` in `desktop/src/main/hostLog.ts` (and `pkg/client/hostlog_unix.go`):
//! `<data dir>` and `<data dir>/logs` are private directories, the log is a new 0600 file `host-<n>.log` created
//! without following a link, and five logs are kept. A host holds a `flock` on the log it writes to (it rotates its
//! own, `core/crates/hostd/src/log_file.rs`): one that is held is never removed.

use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{flock, FlockOperation};

use super::error::StartError;
use super::private::{check_private, create_new_private, ensure_private_dir, open_nofollow_read, S_IFMT, S_IFREG};

const KEEP: usize = 5;
const MAX_ATTEMPTS: u32 = 1024;

/// `n` of `host-<n>.log`; nothing else matches.
pub fn parse_log_number(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("host-")?.strip_suffix(".log")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn list_logs(dir: &Path) -> Vec<(u64, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut logs: Vec<(u64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let number = parse_log_number(entry.file_name().to_str()?)?;
            let regular = fs::symlink_metadata(entry.path()).ok()?.mode() & S_IFMT == S_IFREG;
            regular.then(|| (number, entry.path()))
        })
        .collect();
    logs.sort_by_key(|log| std::cmp::Reverse(log.0));
    logs
}

/// Removes the oldest logs that no host writes to, down to `KEEP`, never `current`.
fn prune(dir: &Path, current: u64) {
    let logs = list_logs(dir);
    let mut over = logs.len().saturating_sub(KEEP);
    for (number, old) in logs.into_iter().rev() {
        if over == 0 {
            return;
        }
        if number == current {
            continue;
        }
        // Held while it is removed, and let go as it is closed.
        let Ok(Some(file)) = open_nofollow_read(&old) else { continue };
        if flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok() && fs::remove_file(old).is_ok() {
            over -= 1;
        }
    }
}

/// Creates the next 0600 log (returned open) in `<data_dir>/logs` and prunes the old ones.
pub fn open_host_log(data_dir: &Path, uid: u32) -> Result<File, StartError> {
    ensure_private_dir(data_dir, uid)?;
    let logs_dir = data_dir.join("logs");
    ensure_private_dir(&logs_dir, uid)?;
    let mut next = list_logs(&logs_dir).first().map_or(0, |(n, _)| *n);
    for _ in 0..MAX_ATTEMPTS {
        next += 1;
        let path = logs_dir.join(format!("host-{next}.log"));
        match create_new_private(&path) {
            Ok(file) => {
                let meta = file.metadata().map_err(|_| StartError::Untrusted(format!("{} cannot be inspected", path.display())))?;
                check_private(&meta, uid, false, &path)?;
                prune(&logs_dir, next);
                return Ok(file);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(StartError::Untrusted(format!("{} cannot be created ({})", path.display(), err.kind()))),
        }
    }
    Err(StartError::Untrusted("the host log sequence is exhausted".into()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{symlink, PermissionsExt};

    use super::*;
    use crate::private::uid;

    fn data_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[test]
    fn only_host_n_log_names_count() {
        assert_eq!(parse_log_number("host-12.log"), Some(12));
        for bad in ["host-.log", "host-1.txt", "host-1a.log", "xhost-1.log", "host--1.log", "host-1.log.bak"] {
            assert_eq!(parse_log_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn logs_are_numbered_0600_and_pruned_to_five() {
        let dir = data_dir();
        for _ in 0..8 {
            let log = open_host_log(dir.path(), uid()).unwrap();
            assert_eq!(log.metadata().unwrap().mode() & 0o777, 0o600);
        }
        let logs = list_logs(&dir.path().join("logs"));
        assert_eq!(logs.iter().map(|l| l.0).collect::<Vec<_>>(), vec![8, 7, 6, 5, 4]);
        assert_eq!(fs::metadata(dir.path().join("logs")).unwrap().mode() & 0o777, 0o700);
    }

    #[test]
    fn a_log_a_host_writes_to_is_not_removed() {
        let dir = data_dir();
        let first = open_host_log(dir.path(), uid()).unwrap();
        flock(&first, FlockOperation::NonBlockingLockExclusive).unwrap();
        for _ in 0..7 {
            open_host_log(dir.path(), uid()).unwrap();
        }
        let numbers = |dir: &Path| list_logs(&dir.join("logs")).iter().map(|l| l.0).collect::<Vec<_>>();
        assert_eq!(numbers(dir.path()), vec![8, 7, 6, 5, 1]);
        // A process forked meanwhile holds a copy of the lock until its exec: unlocking frees it for every copy.
        flock(&first, FlockOperation::Unlock).unwrap();
        drop(first);
        open_host_log(dir.path(), uid()).unwrap();
        assert_eq!(numbers(dir.path()), vec![9, 8, 7, 6, 5]);
    }

    #[test]
    fn a_loose_or_linked_data_dir_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(open_host_log(dir.path(), uid()), Err(StartError::Untrusted(_))));
        let real = data_dir();
        let holder = data_dir();
        let link = holder.path().join("link");
        symlink(real.path(), &link).unwrap();
        assert!(matches!(open_host_log(&link, uid()), Err(StartError::Untrusted(_))));
    }

    #[test]
    fn another_uid_is_refused() {
        let dir = data_dir();
        assert!(open_host_log(dir.path(), uid() + 1).is_err());
    }
}
