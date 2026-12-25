//! One walk of a work tree before git reads it. A FIFO or a device where git reads its rules would
//! hold every snapshot to its cap, so it is refused first; the directories that are repositories of
//! their own are noted. No link is followed into a directory and no file is read but a `.git` file.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rustix::fs::{statat, AtFlags, Dir, FileType};

use crate::error::{self, Result};
use crate::safefs::Tree;

/// The most bytes read of a `.git` file.
const MAX_POINTER: u64 = 4096;

/// A directory below the root with a `.git` of its own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Repository {
    pub(crate) path: Vec<u8>,
    /// Another working tree of a repository that is kept elsewhere.
    pub(crate) worktree: bool,
}

/// What a walk found, the shallow directories first.
#[derive(Default)]
pub(crate) struct Found {
    pub(crate) repositories: Vec<Repository>,
    /// A bound cut the walk short.
    pub(crate) truncated: bool,
}

/// The bounds of one walk.
#[derive(Clone, Copy)]
pub(crate) struct Bounds {
    pub(crate) entries: usize,
    pub(crate) depth: usize,
    pub(crate) repositories: usize,
}

fn refused() -> error::Error {
    error::too_large("a special file stands where git reads its rules")
}

fn joined(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(dir.len() + name.len() + 1);
    if !dir.is_empty() {
        out.extend_from_slice(dir);
        out.push(b'/');
    }
    out.extend_from_slice(name);
    out
}

/// Refuses `path` when it is there and is neither a file nor a directory.
fn plain(path: &Path) -> Result<()> {
    match std::fs::metadata(path) {
        Ok(meta) if !meta.is_file() && !meta.is_dir() => Err(refused()),
        _ => Ok(()),
    }
}

/// The git directory a `.git` file names.
pub(crate) fn pointer(holder: &Path, raw: &[u8]) -> Option<PathBuf> {
    let target = raw.strip_prefix(b"gitdir: ")?;
    let end = target.iter().position(|b| matches!(b, b'\n' | b'\r')).unwrap_or(target.len());
    let target = &target[..end];
    (!target.is_empty()).then(|| holder.join(OsStr::from_bytes(target)))
}

/// Checks the `.git` entry of `dir` and says whether it is a linked working tree.
fn git_entry(tree: &Tree, root: &Path, dir: &[u8], kind: FileType) -> Result<bool> {
    let holder = root.join(OsStr::from_bytes(dir));
    let dot = joined(dir, b".git");
    let target = match kind {
        FileType::Directory => holder.join(".git"),
        FileType::Symlink => root.join(OsStr::from_bytes(&dot)),
        FileType::RegularFile => {
            let mut raw = Vec::new();
            let read = tree.open_regular(&dot).and_then(|file| file.take(MAX_POINTER).read_to_end(&mut raw));
            match read.ok().and_then(|_| pointer(&holder, &raw)) {
                Some(target) => target,
                None => return Ok(false),
            }
        }
        _ => return Err(refused()),
    };
    plain(&target)?;
    plain(&target.join("HEAD"))?;
    plain(&target.join("commondir"))?;
    Ok(target.join("commondir").is_file())
}

struct Walker<'a> {
    tree: &'a Tree,
    root: &'a Path,
    bounds: Bounds,
    queue: VecDeque<(Vec<u8>, usize)>,
    found: Found,
}

impl Walker<'_> {
    fn entry(&mut self, prune: &dyn Fn(&[u8]) -> bool, at: &OwnedFd, dir: &[u8], depth: usize, name: &[u8], kind: FileType) -> Result<()> {
        match name {
            b".git" if !dir.is_empty() => {
                let worktree = git_entry(self.tree, self.root, dir, kind)?;
                if self.found.repositories.len() < self.bounds.repositories {
                    self.found.repositories.push(Repository { path: dir.to_vec(), worktree });
                } else {
                    self.found.truncated = true;
                }
                return Ok(());
            }
            b".gitignore" | b".gitattributes" => match kind {
                FileType::RegularFile | FileType::Directory => {}
                FileType::Symlink => {
                    let target = statat(at, OsStr::from_bytes(name), AtFlags::empty());
                    let odd = |raw: u32| !matches!(FileType::from_raw_mode(raw), FileType::RegularFile | FileType::Directory);
                    if target.is_ok_and(|stat| odd(stat.st_mode)) {
                        return Err(refused());
                    }
                }
                _ => return Err(refused()),
            },
            _ => {}
        }
        if kind == FileType::Directory && name != b".git" {
            let child = joined(dir, name);
            if !prune(&child) {
                if depth < self.bounds.depth {
                    self.queue.push_back((child, depth + 1));
                } else {
                    self.found.truncated = true;
                }
            }
        }
        Ok(())
    }
}

/// Walks the tree at `root`, not entering what `prune` names.
pub(crate) fn walk(tree: &Tree, root: &Path, prune: &dyn Fn(&[u8]) -> bool, bounds: Bounds, cancel: &AtomicBool) -> Result<Found> {
    let mut walker = Walker { tree, root, bounds, queue: VecDeque::from([(Vec::new(), 0)]), found: Found::default() };
    let mut seen = 0;
    while let Some((dir, depth)) = walker.queue.pop_front() {
        // A directory that cannot be opened is one git cannot read either.
        let Ok(at) = tree.open_dir(&dir) else { continue };
        let Ok(entries) = Dir::read_from(&at) else { continue };
        for entry in entries.filter_map(std::result::Result::ok) {
            if cancel.load(Ordering::Relaxed) {
                return Err(error::unavailable("the snapshot was stopped"));
            }
            let name = entry.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            seen += 1;
            if seen > bounds.entries {
                walker.found.truncated = true;
                return Ok(walker.found);
            }
            let kind = match entry.file_type() {
                FileType::Unknown => match statat(&at, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(stat) => FileType::from_raw_mode(stat.st_mode),
                    Err(_) => continue,
                },
                known => known,
            };
            walker.entry(prune, &at, &dir, depth, name, kind)?;
        }
    }
    Ok(walker.found)
}
