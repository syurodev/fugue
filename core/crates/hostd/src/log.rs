//! Rotating private log files `<data_dir>/logs/host-<n>.log` (keeping 5 files, matching Go `pkg/client/hostlog_unix.go`).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use fugue_rpc::verify_private_dir;

use crate::config::LogLevel;
use crate::discovery::format_rfc3339_utc;

/// Maximum number of rotated `host-<n>.log` files retained on disk.
pub const MAX_HOST_LOGS: usize = 5;
const LOGS_DIR_NAME: &str = "logs";
const LOG_FILE_MODE: u32 = 0o600;
const MAX_ALLOC_ATTEMPTS: usize = 1024;

/// Structured logger writing fixed-format non-secret lines to `<data_dir>/logs/host-<n>.log`.
pub struct HostLogger {
    min_level: LogLevel,
    #[cfg(test)]
    path: PathBuf,
    file: Mutex<File>,
}

impl HostLogger {
    /// Opens the next sequential `host-<n>.log` (mode `0600`) inside `<data_dir>/logs` (mode `0700`) and prunes old files.
    pub fn open(data_dir: &Path, expected_uid: u32, min_level: LogLevel) -> io::Result<Self> {
        let logs_dir = data_dir.join(LOGS_DIR_NAME);
        verify_private_dir(&logs_dir, expected_uid, true)
            .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, format!("verify logs directory: {e}")))?;
        let dir_lock = File::open(&logs_dir)?;
        dir_lock.lock()?;

        let existing = list_host_logs(&logs_dir)?;
        let mut next_num = existing.first().map_or(0, |(n, _)| *n);
        for _ in 0..MAX_ALLOC_ATTEMPTS {
            next_num = next_num.saturating_add(1);
            let name = format!("host-{next_num}.log");
            let path = logs_dir.join(&name);
            match OpenOptions::new().write(true).create_new(true).mode(LOG_FILE_MODE).open(&path) {
                Ok(file) => {
                    prune_host_logs(&logs_dir)?;
                    let _ = dir_lock.unlock();
                    return Ok(Self {
                        min_level,
                        #[cfg(test)]
                        path,
                        file: Mutex::new(file),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    let _ = dir_lock.unlock();
                    return Err(e);
                }
            }
        }
        let _ = dir_lock.unlock();
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "host log sequence exhausted"))
    }

    /// Returns the path of the active log file.
    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes a single sanitized log line if `level >= min_level`. Never pass secrets or raw user payloads.
    pub fn log(&self, level: LogLevel, message: &str) {
        if level < self.min_level {
            return;
        }
        let ts = format_rfc3339_utc(SystemTime::now());
        let safe_msg = sanitize_log_line(message);
        if let Ok(mut file) = self.file.lock() {
            let _ = writeln!(file, "{ts} level={} msg={safe_msg}", level.as_str());
        }
    }
}

fn sanitize_log_line(message: &str) -> String {
    message.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).collect()
}

fn parse_host_log_number(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("host-")?.strip_suffix(".log")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()
}

fn list_host_logs(logs_dir: &Path) -> io::Result<Vec<(u64, String)>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(logs_dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(num) = parse_host_log_number(&name) else {
            continue;
        };
        if let Ok(meta) = fs::symlink_metadata(entry.path()) {
            if meta.file_type().is_file() {
                entries.push((num, name));
            }
        }
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    Ok(entries)
}

fn prune_host_logs(logs_dir: &Path) -> io::Result<()> {
    let entries = list_host_logs(logs_dir)?;
    if entries.len() <= MAX_HOST_LOGS {
        return Ok(());
    }
    for (_, name) in &entries[MAX_HOST_LOGS..] {
        let _ = fs::remove_file(logs_dir.join(name));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::DirBuilder;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::sync::atomic::{AtomicU64, Ordering};

    static LOG_TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir() -> PathBuf {
        let seq = LOG_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fugue-hostd-log-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn rotates_and_keeps_only_five_host_logs_and_sanitizes_newlines() {
        let dir = temp_dir();
        let uid = fugue_rpc::current_euid().unwrap();

        let mut last_path = PathBuf::new();
        for i in 1..=7 {
            let logger = HostLogger::open(&dir, uid, LogLevel::Info).unwrap();
            let meta = fs::metadata(logger.path()).unwrap();
            assert_eq!(meta.mode() & 0o7777, LOG_FILE_MODE);
            logger.log(LogLevel::Debug, "filtered");
            logger.log(LogLevel::Info, &format!("boot {i}\nforged\rline"));
            last_path = logger.path().to_path_buf();
        }

        let remaining = list_host_logs(&dir.join(LOGS_DIR_NAME)).unwrap();
        assert_eq!(remaining.len(), MAX_HOST_LOGS);
        assert_eq!(remaining[0].0, 7);
        assert_eq!(remaining[4].0, 3);

        let contents = fs::read_to_string(&last_path).unwrap();
        assert!(contents.contains("boot 7 forged line"));
        assert_eq!(contents.lines().count(), 1);
        assert!(!contents.contains("filtered"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_broad_logs_directory() {
        let dir = temp_dir();
        let uid = fugue_rpc::current_euid().unwrap();
        let logs_dir = dir.join(LOGS_DIR_NAME);
        DirBuilder::new().mode(0o755).create(&logs_dir).unwrap();
        fs::set_permissions(&logs_dir, fs::Permissions::from_mode(0o755)).unwrap();

        let err = HostLogger::open(&dir, uid, LogLevel::Info).err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

        let _ = fs::remove_dir_all(&dir);
    }
}
