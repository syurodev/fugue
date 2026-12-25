//! Descriptor-relative file system access. A path below a directory is walked one component at a
//! time with `openat` and `O_NOFOLLOW`, symlinks are read and followed by hand, and the walk never
//! leaves the directory it started in. What is checked is what was opened.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, Stat};
use rustix::io::Errno;

const MAX_LINKS: usize = 40;
const MAX_DEPTH: usize = 256;

const DIR_FLAGS: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);
/// A directory only passed through needs no read permission, where the system can say so.
#[cfg(any(target_os = "linux", target_os = "android"))]
const PASS_FLAGS: OFlags = OFlags::PATH.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const PASS_FLAGS: OFlags = DIR_FLAGS;
const READ_FLAGS: OFlags = OFlags::RDONLY.union(OFlags::NOFOLLOW).union(OFlags::NONBLOCK).union(OFlags::NOCTTY).union(OFlags::CLOEXEC);

/// The identity of a file: what two names of it share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Identity(u64, u64);

pub(crate) fn identity(stat: &Stat) -> Identity {
    // The fields differ in type between the platforms.
    #[allow(clippy::unnecessary_cast)]
    Identity(stat.st_dev as u64, stat.st_ino as u64)
}

pub(crate) fn kind_of(stat: &Stat) -> FileType {
    FileType::from_raw_mode(stat.st_mode)
}

pub(crate) fn identity_of(fd: BorrowedFd<'_>) -> io::Result<Identity> {
    Ok(identity(&rustix::fs::fstat(fd)?))
}

/// The identity of what `path` leads to, symlinks followed.
pub(crate) fn path_identity(path: &Path) -> Option<Identity> {
    rustix::fs::stat(path).ok().map(|stat| identity(&stat))
}

/// Opens a directory; a symlink as the last element is refused.
pub(crate) fn open_dir(path: &Path) -> io::Result<OwnedFd> {
    Ok(rustix::fs::open(path, DIR_FLAGS, Mode::empty())?)
}

pub(crate) fn open_dir_at(dir: BorrowedFd<'_>, name: &OsStr) -> io::Result<OwnedFd> {
    Ok(rustix::fs::openat(dir, name, DIR_FLAGS, Mode::empty())?)
}

/// Opens a directory to walk through it; its names cannot be read from this descriptor.
fn pass_at(dir: BorrowedFd<'_>, name: &OsStr) -> io::Result<OwnedFd> {
    Ok(rustix::fs::openat(dir, name, PASS_FLAGS, Mode::empty())?)
}

pub(crate) fn stat_at(dir: BorrowedFd<'_>, name: &OsStr) -> io::Result<Stat> {
    Ok(rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?)
}

/// Opens a canonical absolute directory one element at a time, so that no element of it can be a
/// symlink. It returns the descriptors from `/` down to the directory.
pub(crate) fn open_canonical_dir(path: &Path) -> io::Result<Vec<OwnedFd>> {
    let mut chain = vec![rustix::fs::open("/", PASS_FLAGS, Mode::empty())?];
    for part in path.components() {
        match part {
            Component::RootDir => {}
            Component::Normal(name) if chain.len() <= MAX_DEPTH => {
                let next = pass_at(chain[chain.len() - 1].as_fd(), name)?;
                chain.push(next);
            }
            _ => return Err(Errno::INVAL.into()),
        }
    }
    Ok(chain)
}

/// Why a walk stopped.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Walk {
    /// It would leave the directory.
    Outside,
    /// An element does not exist or is not what a path needs.
    Missing,
    /// The system refused.
    Failed,
}

/// Where a walk ended.
pub(crate) struct Place {
    /// The directories from `/` to the parent of the leaf.
    pub dirs: Vec<OwnedFd>,
    /// How many of `dirs` lead to the directory the walk started in, itself included.
    root_len: usize,
    /// The names below the start, the leaf last, symlinks resolved.
    pub names: Vec<OsString>,
    /// What was found at the leaf; `None` when it, or a directory above it, does not exist.
    pub stat: Option<Stat>,
    /// The names that do not exist yet after the last directory of `dirs`, the leaf included.
    pub missing: Vec<OsString>,
}

impl Place {
    /// The directory that holds the leaf.
    pub fn parent(&self) -> BorrowedFd<'_> {
        self.dirs[self.dirs.len() - 1].as_fd()
    }

    /// The leaf, `None` when the walk ended at the start directory or the leaf is missing.
    pub fn leaf(&self) -> Option<&OsStr> {
        self.stat.as_ref()?;
        self.names.last().map(OsString::as_os_str)
    }

    /// The path below the start directory.
    pub fn relative(&self) -> PathBuf {
        self.names.iter().collect()
    }

    /// Whether the leaf or a directory above it is one of `set`.
    pub fn passes_through(&self, set: &[Identity]) -> bool {
        let below = self.stat.as_ref().map(identity);
        self.dirs.iter().filter_map(|dir| identity_of(dir.as_fd()).ok()).chain(below).any(|id| set.contains(&id))
    }

    /// Whether every directory above the leaf could be identified.
    pub fn identified(&self) -> bool {
        self.dirs.iter().all(|dir| identity_of(dir.as_fd()).is_ok())
    }

    /// Opens the leaf for reading if it is a regular file: nothing blocks and no link is followed.
    pub fn open_regular(&self) -> Result<(File, Stat), Walk> {
        let name = self.leaf().ok_or(Walk::Missing)?;
        // A device or a FIFO is not even opened.
        if self.stat.as_ref().map(kind_of) != Some(FileType::RegularFile) {
            return Err(Walk::Missing);
        }
        open_regular_at(self.parent(), name)
    }
}

pub(crate) fn open_regular_at(dir: BorrowedFd<'_>, name: &OsStr) -> Result<(File, Stat), Walk> {
    let fd = rustix::fs::openat(dir, name, READ_FLAGS, Mode::empty()).map_err(|_| Walk::Missing)?;
    let stat = rustix::fs::fstat(&fd).map_err(|_| Walk::Failed)?;
    if kind_of(&stat) != FileType::RegularFile {
        return Err(Walk::Missing);
    }
    Ok((File::from(fd), stat))
}

/// The names of a relative path without `.`; `..` removes the name before it, as Go's
/// `filepath.Clean` does before it resolves. `None` when it is absolute, holds NUL or leaves.
pub(crate) fn clean_relative(path: &str) -> Option<Vec<OsString>> {
    if path.starts_with('/') || path.contains('\0') {
        return None;
    }
    let mut out: Vec<OsString> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            name => out.push(OsString::from(name)),
        }
    }
    Some(out)
}

/// Walks `names` below the canonical directory `root`, following symlinks that stay inside it.
pub(crate) fn walk(root: &Path, names: Vec<OsString>) -> Result<Place, Walk> {
    let dirs = open_canonical_dir(root).map_err(|_| Walk::Missing)?;
    let root_len = dirs.len();
    let mut place = Place { dirs, root_len, names: Vec::new(), stat: None, missing: Vec::new() };
    let mut queue: VecDeque<OsString> = names.into();
    let mut links = 0;
    while let Some(name) = queue.pop_front() {
        if name == "." {
            continue;
        }
        if name == ".." {
            // Only a link target holds it.
            if place.names.is_empty() {
                return Err(Walk::Outside);
            }
            place.names.pop();
            place.dirs.pop();
            continue;
        }
        let stat = match stat_at(place.parent(), &name) {
            Ok(stat) => stat,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if queue.iter().any(|rest| rest == ".." || rest == ".") {
                    return Err(Walk::Missing);
                }
                place.missing.push(name.clone());
                place.missing.extend(queue.iter().cloned());
                place.names.extend(place.missing.iter().cloned());
                return Ok(place);
            }
            Err(_) => return Err(Walk::Failed),
        };
        match kind_of(&stat) {
            FileType::Symlink => {
                links += 1;
                if links > MAX_LINKS {
                    return Err(Walk::Missing);
                }
                follow(root, &name, &mut place, &mut queue)?;
            }
            FileType::Directory if !queue.is_empty() => {
                if place.dirs.len() - place.root_len >= MAX_DEPTH {
                    return Err(Walk::Failed);
                }
                let dir = pass_at(place.parent(), &name).map_err(|_| Walk::Missing)?;
                place.dirs.push(dir);
                place.names.push(name);
            }
            _ if !queue.is_empty() => return Err(Walk::Missing),
            _ => {
                place.names.push(name);
                place.stat = Some(stat);
                return Ok(place);
            }
        }
    }
    // The path ended at a directory already entered: step back so that it is the leaf.
    if place.names.is_empty() {
        place.stat = rustix::fs::fstat(place.parent()).ok();
    } else {
        let dir = place.dirs.pop().ok_or(Walk::Failed)?;
        place.stat = Some(rustix::fs::fstat(&dir).map_err(|_| Walk::Failed)?);
    }
    Ok(place)
}

/// Puts the target of the link `name` in front of the queue.
fn follow(root: &Path, name: &OsStr, place: &mut Place, queue: &mut VecDeque<OsString>) -> Result<(), Walk> {
    let target = rustix::fs::readlinkat(place.parent(), name, Vec::new()).map_err(|_| Walk::Failed)?;
    let target = Path::new(OsStr::from_bytes(target.to_bytes()));
    let below = if target.is_absolute() {
        let below = target.strip_prefix(root).map_err(|_| Walk::Outside)?;
        place.dirs.truncate(place.root_len);
        place.names.clear();
        below
    } else {
        target
    };
    let parts: Vec<OsString> = below
        .as_os_str()
        .as_bytes()
        .split(|b| *b == b'/')
        .filter(|part| !part.is_empty())
        .map(|part| OsStr::from_bytes(part).to_owned())
        .collect();
    if parts.len() + queue.len() > MAX_DEPTH {
        return Err(Walk::Failed);
    }
    for part in parts.into_iter().rev() {
        queue.push_front(part);
    }
    Ok(())
}

/// Reads at most `limit` bytes.
pub(crate) fn read_up_to(file: &mut File, limit: usize) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    file.take(limit as u64).read_to_end(&mut raw)?;
    Ok(raw)
}

/// Removes the temporary file unless it was renamed.
struct Temporary<'a> {
    dir: BorrowedFd<'a>,
    name: String,
    kept: bool,
}

impl Drop for Temporary<'_> {
    fn drop(&mut self) {
        if !self.kept {
            // A stray dot file is all that stays; the write already failed.
            let _ = rustix::fs::unlinkat(self.dir, &self.name, AtFlags::empty());
        }
    }
}

/// Replaces `name` in `dir` by a file with `data` and `mode`, atomically: a crash leaves the old
/// file or the new one. `unique` makes the temporary name; whatever is at `name` is replaced.
pub(crate) fn replace(dir: BorrowedFd<'_>, name: &OsStr, data: &[u8], mode: u32, unique: &str) -> io::Result<()> {
    replace_if(dir, name, data, mode, unique, || true).map(drop)
}

/// [`replace`], unless `still` says no when the new file is ready to take the place; false then.
pub(crate) fn replace_if(
    dir: BorrowedFd<'_>,
    name: &OsStr,
    data: &[u8],
    mode: u32,
    unique: &str,
    still: impl FnOnce() -> bool,
) -> io::Result<bool> {
    let temporary = format!(".fugue-save-{unique}");
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(dir, &temporary, flags, Mode::RUSR | Mode::WUSR)?;
    let mut guard = Temporary { dir, name: temporary, kept: false };
    #[allow(clippy::unnecessary_cast)]
    rustix::fs::fchmod(&fd, Mode::from_raw_mode((mode & 0o777) as _))?;
    let mut file = File::from(fd);
    file.write_all(data)?;
    file.sync_all()?;
    if !still() {
        return Ok(false);
    }
    rustix::fs::renameat(dir, &guard.name, dir, name)?;
    guard.kept = true;
    // Some file systems cannot sync a directory; the file itself is flushed.
    let _ = sync_dir(dir);
    Ok(true)
}

/// Flushes the names of a directory; `dir` may be open only to pass through it.
pub(crate) fn sync_dir(dir: BorrowedFd<'_>) -> io::Result<()> {
    Ok(rustix::fs::fsync(open_dir_at(dir, ".".as_ref())?)?)
}

/// The names in an open directory, without `.` and `..`, handed to `visit` until it says stop.
pub(crate) fn each_name(dir: BorrowedFd<'_>, mut visit: impl FnMut(OsString) -> bool) -> io::Result<()> {
    for entry in rustix::fs::Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if name != b"." && name != b".." && !visit(OsStr::from_bytes(name).to_owned()) {
            break;
        }
    }
    Ok(())
}

/// Whether [`remove_tree`] can walk the whole tree: nothing is changed.
pub(crate) fn removable(dir: BorrowedFd<'_>, name: &OsStr, depth: usize) -> io::Result<()> {
    removable_by(dir, name, depth, rustix::process::geteuid().as_raw())
}

/// [`removable`] for the user `owner`: a directory of another could not be given the owner bits.
pub(crate) fn removable_by(dir: BorrowedFd<'_>, name: &OsStr, depth: usize, owner: u32) -> io::Result<()> {
    let stat = stat_at(dir, name)?;
    if kind_of(&stat) != FileType::Directory {
        return Ok(());
    }
    let child = open_dir_at(dir, name)?;
    let found = rustix::fs::fstat(&child)?;
    if found.st_uid != owner {
        return Err(Errno::PERM.into());
    }
    if depth >= MAX_DEPTH || found.st_dev != rustix::fs::fstat(dir)?.st_dev {
        return Err(Errno::XDEV.into());
    }
    let mut names = Vec::new();
    each_name(child.as_fd(), |name| {
        names.push(name);
        true
    })?;
    names.iter().try_for_each(|name| removable_by(child.as_fd(), name, depth + 1, owner))
}

/// Removes the entry `name` of `dir` and everything below it, following no link and crossing no
/// mount of another device.
pub(crate) fn remove_tree(dir: BorrowedFd<'_>, name: &OsStr, depth: usize) -> io::Result<()> {
    let stat = stat_at(dir, name)?;
    if kind_of(&stat) != FileType::Directory {
        return Ok(rustix::fs::unlinkat(dir, name, AtFlags::empty())?);
    }
    let child = open_dir_at(dir, name)?;
    if depth >= MAX_DEPTH || rustix::fs::fstat(&child)?.st_dev != rustix::fs::fstat(dir)?.st_dev {
        return Err(Errno::XDEV.into());
    }
    // A directory without its own write or search bit keeps what is in it.
    #[allow(clippy::unnecessary_cast)]
    let mode = rustix::fs::fstat(&child)?.st_mode as u32;
    if mode & 0o700 != 0o700 {
        #[allow(clippy::unnecessary_cast)]
        rustix::fs::fchmod(&child, Mode::from_raw_mode(((mode & 0o777) | 0o700) as _))?;
    }
    let mut names = Vec::new();
    each_name(child.as_fd(), |name| {
        names.push(name);
        true
    })?;
    for name in names {
        remove_tree(child.as_fd(), &name, depth + 1)?;
    }
    Ok(rustix::fs::unlinkat(dir, name, AtFlags::REMOVEDIR)?)
}
