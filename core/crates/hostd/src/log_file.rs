//! The files of the host log. A host outlives the app that started it, so it bounds its log by
//! itself: when its stderr is `<data_dir>/logs/host-<n>.log`, it starts the next file before one
//! is full and points stdout and stderr at it, so a panic line goes to the current file too.
//!
//! The file a host writes to is locked with `flock` for as long as it is open. Nothing that
//! removes old logs, here or in the launcher, removes a locked one.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use rustix::fs::{self, AtFlags, Dir, FileType, FlockOperation, Mode, OFlags, CWD};
use rustix::io::Errno;

/// The most one log file holds.
const MAX_FILE: u64 = 20 << 20;
/// Kept free below [`MAX_FILE`] for what reaches stderr without the logger: a panic line.
const RESERVE: u64 = 64 << 10;
/// The most log files in the directory.
const KEEP: usize = 5;
const MAX_ATTEMPTS: u32 = 1024;

/// `n` of `host-<n>.log`; nothing else matches.
fn number(name: &[u8]) -> Option<u64> {
    let digits = name.strip_prefix(b"host-")?.strip_suffix(b".log")?;
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

fn name(number: u64) -> String {
    format!("host-{number}.log")
}

/// The logs directory, open: a real directory of `uid` with mode 0700, made when it is not there.
fn open_logs(logs: &Path, uid: u32) -> io::Result<OwnedFd> {
    match fs::mkdir(logs, Mode::RWXU) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(err) => return Err(err.into()),
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = fs::openat(CWD, logs, flags, Mode::empty())?;
    let stat = fs::fstat(&dir)?;
    // The mode bits differ in type between the platforms.
    #[allow(clippy::unnecessary_cast)]
    let mode = stat.st_mode as u32 & 0o777;
    if stat.st_uid != uid || mode != 0o700 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

/// The numbers of the regular files named as logs, the oldest first.
fn list(dir: &OwnedFd) -> io::Result<Vec<u64>> {
    let mut out = Vec::new();
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let Some(found) = number(entry.file_name().to_bytes()) else { continue };
        let regular = fs::statat(dir, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile);
        if regular {
            out.push(found);
        }
    }
    out.sort_unstable();
    Ok(out)
}

fn lock(file: impl AsFd) -> bool {
    fs::flock(file, FlockOperation::NonBlockingLockExclusive).is_ok()
}

/// Removes the oldest logs that no host writes to, down to [`KEEP`].
fn prune(dir: &OwnedFd, current: u64) {
    let Ok(logs) = list(dir) else { return };
    let mut over = logs.len().saturating_sub(KEEP);
    for old in logs {
        if over == 0 {
            return;
        }
        if old == current {
            continue;
        }
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        // Held while it is removed, and let go as it is closed.
        let Ok(file) = fs::openat(dir, name(old), flags, Mode::empty()) else { continue };
        if lock(&file) && fs::unlinkat(dir, name(old), AtFlags::empty()).is_ok() {
            over -= 1;
        }
    }
}

/// The log file a host writes to, and what starts the next one.
pub(crate) struct Rotating {
    logs: PathBuf,
    uid: u32,
    file: File,
    number: u64,
    /// A file is started before this many bytes are passed.
    limit: u64,
    /// Whether stdout and stderr follow the current file.
    onto_stderr: bool,
}

impl Rotating {
    /// Takes over `given`, the stderr of the process, when it is one of the logs under
    /// `data_dir`; none when it is a terminal, a pipe or another file.
    pub(crate) fn adopt(data_dir: &Path, uid: u32, given: BorrowedFd<'_>) -> Option<Self> {
        let own = fs::fstat(given).ok()?;
        if FileType::from_raw_mode(own.st_mode) != FileType::RegularFile || own.st_uid != uid {
            return None;
        }
        let logs = data_dir.join("logs");
        let dir = open_logs(&logs, uid).ok()?;
        let same = |found: &u64| {
            fs::statat(&dir, name(*found), AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|stat| (stat.st_dev, stat.st_ino) == (own.st_dev, own.st_ino))
        };
        let number = list(&dir).ok()?.into_iter().find(same)?;
        let file = File::from(given.try_clone_to_owned().ok()?);
        lock(&file);
        prune(&dir, number);
        Some(Self { logs, uid, file, number, limit: MAX_FILE - RESERVE, onto_stderr: true })
    }

    /// Starts the next file, leaves the old one and removes what is over.
    fn rotate(&mut self) -> io::Result<()> {
        let dir = open_logs(&self.logs, self.uid)?;
        let mut next = list(&dir)?.last().copied().unwrap_or_default().max(self.number);
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        for _ in 0..MAX_ATTEMPTS {
            next = next.checked_add(1).ok_or(io::ErrorKind::AlreadyExists)?;
            let file = match fs::openat(&dir, name(next), flags, Mode::RUSR | Mode::WUSR) {
                Ok(file) => File::from(file),
                Err(Errno::EXIST) => continue,
                Err(err) => return Err(err.into()),
            };
            lock(&file);
            if self.onto_stderr {
                rustix::stdio::dup2_stdout(&file)?;
                rustix::stdio::dup2_stderr(&file)?;
            }
            // Closing the old one is not enough to give up its lock: a child forked beside this
            // holds a copy of the descriptor until its exec, and the lock stays with it.
            let _ = fs::flock(&self.file, FlockOperation::Unlock);
            (self.file, self.number) = (file, next);
            prune(&dir, next);
            return Ok(());
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Appends `line`, in the next file when this one has no room for it or is gone. It is
    /// dropped when the disk takes none, or when the file is full and no other can be started.
    ///
    /// What reaches the file without the logger, as a panic line does, counts against its size.
    pub(crate) fn write(&mut self, line: &[u8]) {
        let (size, gone) =
            fs::fstat(&self.file).map(|stat| (u64::try_from(stat.st_size).unwrap_or_default(), stat.st_nlink == 0)).unwrap_or_default();
        let full = size.saturating_add(line.len() as u64) > self.limit;
        if (full || gone) && self.rotate().is_err() && full {
            return;
        }
        // A disk that takes nothing loses the line; nothing waits for it.
        let _ = self.file.write_all(line);
    }
}

#[cfg(test)]
#[path = "tests/log_file.rs"]
mod tests;
