//! The process table of a Linux `/proc`.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use rustix::fd::OwnedFd;
use rustix::fs::{open, openat, Mode, OFlags};
use rustix::io::Errno;

use crate::procstat::{linux_token, parse_stat, Stat};
use crate::sweep::{read_settled, Listed, ListingSweeper, Read, Sweeper};
#[cfg(target_os = "linux")]
use crate::table::Claim;
use crate::table::{Entry, Table, TokenError};

/// Holds a whole stat line: 52 numeric fields and a command name of at most 64 bytes.
const STAT_SIZE: usize = 4096;

pub(crate) struct Procfs {
    root: PathBuf,
    /// Opened once: resolving the root for every process tripled the cost of a scan.
    dir: OnceLock<OwnedFd>,
    boot_id: OnceLock<String>,
}

impl Procfs {
    pub(crate) fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), dir: OnceLock::new(), boot_id: OnceLock::new() }
    }

    pub(crate) fn boot_id(&self) -> io::Result<&str> {
        if let Some(id) = self.boot_id.get() {
            return Ok(id);
        }
        let id = fs::read_to_string(self.root.join("sys/kernel/random/boot_id"))?;
        let id = id.trim();
        if id.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "empty boot_id"));
        }
        Ok(self.boot_id.get_or_init(|| id.to_owned()))
    }

    fn dir(&self) -> io::Result<&OwnedFd> {
        if let Some(dir) = self.dir.get() {
            return Ok(dir);
        }
        let dir = open(&self.root, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        Ok(self.dir.get_or_init(|| dir))
    }

    fn read_stat(&self, pid: i32) -> io::Result<Option<Stat>> {
        let read = || -> Result<Option<Stat>, Errno> {
            let dir = self.dir().map_err(|err| Errno::from_io_error(&err).unwrap_or(Errno::IO))?;
            let file = openat(dir, format!("{pid}/stat"), OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty())?;
            let mut line = [0u8; STAT_SIZE];
            let length = rustix::io::read(&file, &mut line)?;
            Ok(parse_stat(&String::from_utf8_lossy(&line[..length])))
        };
        read().map_err(io::Error::from)
    }

    /// The start token of a child of this host that is not reaped yet: valid even when it has
    /// already exited, since its pid cannot be reused.
    pub(crate) fn child_token(&self, pid: i32) -> Option<String> {
        let boot_id = self.boot_id().ok()?;
        let stat = self.read_stat(pid).ok()??;
        (stat.pid == pid).then(|| linux_token(boot_id, stat.start_time))
    }
}

/// Failures that mean the process is not there to be read. Anything else must not be taken for an
/// exit: it would report a live tree as empty.
fn gone(err: &io::Error) -> bool {
    matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied | io::ErrorKind::NotADirectory)
        || Errno::from_io_error(err) == Some(Errno::SRCH)
}

impl Listed for Procfs {
    fn list(&self) -> io::Result<Vec<i32>> {
        let mut pids = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            if let Some(pid) = entry?.file_name().to_str().and_then(|name| name.parse::<i32>().ok()).filter(|pid| *pid > 1) {
                pids.push(pid);
            }
        }
        Ok(pids)
    }

    fn read(&self, pid: i32) -> io::Result<Option<Read>> {
        let boot_id = self.boot_id()?;
        match self.read_stat(pid) {
            // A line that does not parse as a live process is a zombie or an exit.
            Ok(stat) => Ok(stat.filter(|stat| stat.live).map(|stat| Read {
                entry: Entry { pid: stat.pid, ppid: stat.ppid, pgid: stat.pgid, token: linux_token(boot_id, stat.start_time) },
                kernel_thread: stat.kernel_thread,
            })),
            Err(err) if gone(&err) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// The `processes` line of `/proc/stat`. The kernel counts a fork after it is visible in the
    /// listing, so an unchanged count means the listing holds nothing new.
    fn forks(&self) -> Option<u64> {
        let stat = fs::read(self.root.join("stat")).ok()?;
        let line = stat.split(|byte| *byte == b'\n').find_map(|line| line.strip_prefix(b"processes "))?;
        std::str::from_utf8(line).ok()?.trim().parse().ok()
    }
}

impl Table for Procfs {
    fn id(&self) -> String {
        self.root.display().to_string()
    }

    fn scan(&self) -> io::Result<Vec<Entry>> {
        self.boot_id()?;
        read_settled(self)
    }

    fn start_token(&self, pid: i32) -> Result<String, TokenError> {
        if pid <= 1 {
            return Err(TokenError::Unreadable);
        }
        // A missing boot_id must not read as a process that does not exist.
        let boot_id = self.boot_id().map_err(|_| TokenError::Unreadable)?;
        match self.read_stat(pid) {
            Ok(Some(stat)) if stat.live => Ok(linux_token(boot_id, stat.start_time)),
            Ok(Some(_)) => Err(TokenError::NotLive),
            Ok(None) => Err(TokenError::Unreadable),
            Err(err) if err.kind() == io::ErrorKind::NotFound || Errno::from_io_error(&err) == Some(Errno::SRCH) => {
                Err(TokenError::NotLive)
            }
            Err(_) => Err(TokenError::Unreadable),
        }
    }

    #[cfg(target_os = "linux")]
    fn inherited(&self, entry: &Entry, mark: &str) -> Claim {
        crate::adopt::inherited(&self.root, entry.pid, entry.ppid, mark)
    }

    #[cfg(target_os = "linux")]
    fn moved(&self, pid: i32) -> bool {
        crate::adopt::moved(&self.root, pid)
    }

    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper> {
        Box::new(ListingSweeper::new(self))
    }
}
