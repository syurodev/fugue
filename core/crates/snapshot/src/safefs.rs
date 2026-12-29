//! Reading a work tree without ever following a symbolic link below its root: what a path is, its
//! link target, and the bytes of a regular file.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use rustix::fs::{self, AtFlags, FileType, Mode, OFlags, CWD};
use rustix::io::Errno;

use crate::repo::Stamp;

/// What a path below the root is. `Missing` also covers a path whose directory is gone, or is now
/// a link or a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    Missing,
    Unreadable,
    Dir,
    Regular { size: u64, exec: bool },
    Symlink,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Parent {
    Real,
    Gone,
    Unreadable,
}

/// The root of a work tree, open.
pub(crate) struct Tree {
    root: OwnedFd,
    dirs: Mutex<HashMap<Vec<u8>, Parent>>,
}

pub(crate) fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

fn split(rel: &[u8]) -> (&[u8], &[u8]) {
    match rel.iter().rposition(|b| *b == b'/') {
        Some(at) => (&rel[..at], &rel[at + 1..]),
        None => (&[], rel),
    }
}

impl Tree {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let root = fs::openat(CWD, path, dir_flags(), Mode::empty())?;
        Ok(Self { root, dirs: Mutex::default() })
    }

    /// A path of the open directory itself, which a process this one starts can enter: only where
    /// the system has one.
    pub(crate) fn held_path(&self) -> Option<PathBuf> {
        cfg!(target_os = "linux").then(|| PathBuf::from(format!("/proc/self/fd/{}", self.root.as_raw_fd())))
    }

    /// Whether `path`, canonical, names the directory that is open.
    pub(crate) fn is_at(&self, path: &Path) -> bool {
        if let Some(held) = self.held_path() {
            return std::fs::read_link(held).is_ok_and(|real| real == path);
        }
        let real = std::fs::canonicalize(path).is_ok_and(|real| real == path);
        let ids = fs::fstat(&self.root).ok().zip(fs::stat(path).ok());
        real && ids.is_some_and(|(open, named)| (open.st_dev, open.st_ino) == (named.st_dev, named.st_ino))
    }

    /// Whether every directory on the way to `dir` is a directory and not a link.
    fn parent(&self, dir: &[u8]) -> Parent {
        if dir.is_empty() {
            return Parent::Real;
        }
        if let Some(known) = self.dirs.lock().unwrap_or_else(PoisonError::into_inner).get(dir) {
            return *known;
        }
        let found = match self.parent(split(dir).0) {
            Parent::Real => match self.stat(dir) {
                Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::Directory => Parent::Real,
                Err(Errno::ACCESS | Errno::PERM) => Parent::Unreadable,
                _ => Parent::Gone,
            },
            other => other,
        };
        self.dirs.lock().unwrap_or_else(PoisonError::into_inner).insert(dir.to_vec(), found);
        found
    }

    fn stat(&self, rel: &[u8]) -> rustix::io::Result<fs::Stat> {
        fs::statat(&self.root, OsStr::from_bytes(rel), AtFlags::SYMLINK_NOFOLLOW)
    }

    /// Whether no directory on the way to `rel` is gone, or is now a link or a file.
    pub(crate) fn reachable(&self, rel: &[u8]) -> bool {
        self.parent(split(rel).0) != Parent::Gone
    }

    /// What `rel` is.
    pub(crate) fn lookup(&self, rel: &[u8]) -> Entry {
        match self.parent(split(rel).0) {
            Parent::Real => {}
            Parent::Gone => return Entry::Missing,
            Parent::Unreadable => return Entry::Unreadable,
        }
        match self.stat(rel) {
            // The fields differ in type between the platforms.
            #[allow(clippy::unnecessary_cast)]
            Ok(stat) => match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => Entry::Dir,
                FileType::Symlink => Entry::Symlink,
                FileType::RegularFile => Entry::Regular { size: stat.st_size as u64, exec: stat.st_mode & 0o100 != 0 },
                _ => Entry::Other,
            },
            Err(Errno::ACCESS | Errno::PERM) => Entry::Unreadable,
            Err(_) => Entry::Missing,
        }
    }

    /// The identity of the file or link at `rel`; none for a directory, whose own times do not
    /// tell what changed below it, and for what cannot be asked about.
    pub(crate) fn stamp(&self, rel: &[u8]) -> Option<Stamp> {
        if self.parent(split(rel).0) != Parent::Real {
            return None;
        }
        let stat = self.stat(rel).ok()?;
        let kind = FileType::from_raw_mode(stat.st_mode);
        // The fields differ in type between the platforms.
        #[allow(clippy::unnecessary_cast)]
        matches!(kind, FileType::RegularFile | FileType::Symlink).then(|| Stamp {
            dev: stat.st_dev as u64,
            ino: stat.st_ino as u64,
            size: stat.st_size as u64,
            mtime: (stat.st_mtime as i64, stat.st_mtime_nsec as i64),
            ctime: (stat.st_ctime as i64, stat.st_ctime_nsec as i64),
        })
    }

    /// The open directory at `rel` (the root for an empty one), reached one name at a time.
    pub(crate) fn open_dir(&self, rel: &[u8]) -> io::Result<OwnedFd> {
        let mut at = self.root.as_fd().try_clone_to_owned()?;
        for part in rel.split(|b| *b == b'/').filter(|part| !part.is_empty()) {
            if part == b".." || part == b"." {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            at = fs::openat(&at, OsStr::from_bytes(part), dir_flags(), Mode::empty())?;
        }
        Ok(at)
    }

    /// The open directory that holds `rel` and the last name.
    fn holder<'a>(&self, rel: &'a [u8]) -> io::Result<(OwnedFd, &'a [u8])> {
        let (dir, name) = split(rel);
        let at = self.open_dir(dir)?;
        if name.is_empty() || name == b".." || name == b"." {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok((at, name))
    }

    /// Opens a regular file for reading; a link, a FIFO or a device is refused without blocking.
    pub(crate) fn open_regular(&self, rel: &[u8]) -> io::Result<std::fs::File> {
        let (dir, name) = self.holder(rel)?;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let fd = fs::openat(&dir, OsStr::from_bytes(name), flags, Mode::empty())?;
        if FileType::from_raw_mode(fs::fstat(&fd)?.st_mode) != FileType::RegularFile {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(fd.into())
    }

    /// The bytes of a regular file, at most `max` and one more, so the caller can tell it is over.
    pub(crate) fn read(&self, rel: &[u8], max: u64) -> io::Result<Vec<u8>> {
        let file = self.open_regular(rel)?;
        let size = file.metadata()?.len().min(max);
        let mut data = Vec::with_capacity(usize::try_from(size).unwrap_or_default() + 1);
        file.take(max.saturating_add(1)).read_to_end(&mut data)?;
        Ok(data)
    }

    pub(crate) fn readlink(&self, rel: &[u8]) -> io::Result<Vec<u8>> {
        let (dir, name) = self.holder(rel)?;
        Ok(fs::readlinkat(&dir, OsStr::from_bytes(name), Vec::new())?.into_bytes())
    }

    /// Whether the directory at `rel` has a `.git` entry of any kind.
    pub(crate) fn has_git(&self, rel: &[u8]) -> bool {
        let mut git = rel.to_vec();
        git.extend_from_slice(b"/.git");
        self.stat(&git).is_ok()
    }
}
