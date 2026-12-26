//! One walk of a work tree before git reads it. A FIFO or a device where git reads its rules would
//! hold every snapshot to its cap, so it is refused first; the directories that are repositories of
//! their own are noted. No link is followed into a directory and no file is read but a `.git` file.

use std::ffi::{CStr, CString, OsStr};
use std::io::Read;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rustix::fs::{openat, statat, AtFlags, Dir, FileType, Mode};

use crate::error::{self, Result};
use crate::repo::linked_worktree;
use crate::safefs::{dir_flags, Tree};

/// The most bytes of a `.git` file, and of the `HEAD` and `commondir` of the directory it names.
const MAX_POINTER: u64 = 4096;
/// The most bytes of an ignore or attributes file: git holds the whole file in memory.
const MAX_RULES: u64 = 1 << 20;

/// A directory below the root with a `.git` of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Repository {
    pub(crate) path: Vec<u8>,
    /// A linked working tree whose git directory points back to it.
    pub(crate) linked: bool,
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
    /// Fail on a special or a very large file where git reads its rules.
    pub(crate) refuse_special: bool,
}

fn refused() -> error::Error {
    error::too_large("a special or very large file stands where git reads its rules")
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

/// Refuses `path` when it is there and is neither a directory nor a file of at most `max` bytes.
fn plain(path: &Path, max: u64) -> Result<()> {
    match std::fs::metadata(path) {
        Ok(meta) if !meta.is_dir() && (!meta.is_file() || meta.len() > max) => Err(refused()),
        _ => Ok(()),
    }
}

/// The same for a rules file open as `name`, a link followed as git follows it.
fn rules(at: BorrowedFd<'_>, name: &CStr, flags: AtFlags) -> Result<()> {
    let Ok(stat) = statat(at, name, flags) else { return Ok(()) };
    let small = u64::try_from(stat.st_size).unwrap_or(u64::MAX) <= MAX_RULES;
    match FileType::from_raw_mode(stat.st_mode) {
        FileType::Directory => Ok(()),
        FileType::RegularFile if small => Ok(()),
        _ => Err(refused()),
    }
}

/// The git directory a `.git` file names.
pub(crate) fn pointer(holder: &Path, raw: &[u8]) -> Option<PathBuf> {
    let target = raw.strip_prefix(b"gitdir: ")?;
    let end = target.iter().position(|b| matches!(b, b'\n' | b'\r')).unwrap_or(target.len());
    let target = &target[..end];
    (!target.is_empty()).then(|| holder.join(OsStr::from_bytes(target)))
}

/// What a `.git` entry names: whether its git directory is that of a linked working tree, and
/// whether that directory points back here.
#[derive(Default, Clone, Copy)]
struct Named {
    worktree: bool,
    linked: bool,
}

/// Whether `name`, in the directory open as `at`, is its `.git`: by its bytes, or because the file
/// system folds case, as macOS does, and `.git` opens it too. Elsewhere a `.GIT` is a directory
/// like any other: git reads in it, so it is walked.
pub(crate) fn is_dot_git(at: BorrowedFd<'_>, name: &CStr) -> bool {
    let bytes = name.to_bytes();
    if !bytes.eq_ignore_ascii_case(b".git") {
        return false;
    }
    let of = |name| statat(at, name, AtFlags::SYMLINK_NOFOLLOW).map(|stat| (stat.st_dev, stat.st_ino));
    bytes == b".git" || matches!((of(name), of(c".git")), (Ok(named), Ok(dot_git)) if named == dot_git)
}

/// Checks the `.git` entry of `dir`. `None` when it names no repository.
fn git_entry(tree: &Tree, root: &Path, dir: &[u8], kind: FileType) -> Result<Option<Named>> {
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
                None => return Ok(None),
            }
        }
        _ => return Err(refused()),
    };
    plain(&target, u64::MAX)?;
    plain(&target.join("HEAD"), MAX_POINTER)?;
    plain(&target.join("commondir"), MAX_POINTER)?;
    if !target.join("HEAD").is_file() {
        return Ok(None);
    }
    let worktree = target.join("commondir").is_file();
    let linked = worktree && kind == FileType::RegularFile && linked_worktree(&target, &root.join(OsStr::from_bytes(&dot))).is_some();
    Ok(Some(Named { worktree, linked }))
}

fn level(path: &[u8]) -> usize {
    path.iter().filter(|b| **b == b'/').count()
}

struct Walker<'a> {
    tree: &'a Tree,
    root: &'a Path,
    bounds: Bounds,
    found: Found,
    /// The entries read so far.
    seen: usize,
}

impl Walker<'_> {
    /// What was found, the shallow ones first and cut to the bound.
    fn ordered(mut self) -> Found {
        let found = &mut self.found;
        found.repositories.sort_by(|a, b| (level(&a.path), &a.path).cmp(&(level(&b.path), &b.path)));
        if found.repositories.len() > self.bounds.repositories {
            found.repositories.truncate(self.bounds.repositories);
            found.truncated = true;
        }
        self.found
    }

    /// What is at `name`, and for a directory to go into, its name.
    fn entry(&mut self, at: BorrowedFd<'_>, dir: &[u8], name: &CStr, kind: FileType) -> Result<bool> {
        let bytes = name.to_bytes();
        let git = is_dot_git(at, name);
        match bytes {
            // A search follows no link, also not to what would make a directory a repository.
            _ if git && !dir.is_empty() && (self.bounds.refuse_special || kind != FileType::Symlink) => {
                let entry = git_entry(self.tree, self.root, dir, kind);
                let Some(named) = (if self.bounds.refuse_special { entry? } else { entry.unwrap_or_default() }) else {
                    return Ok(false);
                };
                // A search does not take linked working trees, so they do not count.
                if self.bounds.refuse_special || !named.worktree {
                    self.found.repositories.push(Repository { path: dir.to_vec(), linked: named.linked });
                }
                return Ok(false);
            }
            b".gitignore" | b".gitattributes" if self.bounds.refuse_special => match kind {
                FileType::Directory => {}
                FileType::RegularFile => rules(at, name, AtFlags::SYMLINK_NOFOLLOW)?,
                FileType::Symlink => rules(at, name, AtFlags::empty())?,
                _ => return Err(refused()),
            },
            _ => {}
        }
        Ok(kind == FileType::Directory && !git)
    }

    /// Walks the directory open as `at`, then those below it, each opened from its parent.
    fn visit(&mut self, at: OwnedFd, dir: &[u8], depth: usize, prune: &dyn Fn(&[u8]) -> bool, cancel: &AtomicBool) -> Result<()> {
        // A directory that cannot be read is one git cannot read either.
        let Ok(mut entries) = Dir::new(at) else { return Ok(()) };
        let mut inside: Vec<CString> = Vec::new();
        while let Some(entry) = entries.read() {
            let Ok(entry) = entry else { continue };
            if cancel.load(Ordering::Relaxed) {
                return Err(error::unavailable("the snapshot was stopped"));
            }
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            self.seen += 1;
            if self.seen > self.bounds.entries {
                self.found.truncated = true;
                return Ok(());
            }
            let at = entries.fd().map_err(|_| error::internal("a directory was lost"))?;
            let kind = match entry.file_type() {
                FileType::Unknown => match statat(at, name, AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(stat) => FileType::from_raw_mode(stat.st_mode),
                    Err(_) => continue,
                },
                known => known,
            };
            if self.entry(at, dir, name, kind)? {
                inside.push(name.to_owned());
            }
        }
        for name in inside {
            let child = joined(dir, name.to_bytes());
            if prune(&child) {
                continue;
            }
            if depth >= self.bounds.depth {
                self.found.truncated = true;
                continue;
            }
            let Ok(at) = entries.fd() else { continue };
            let Ok(below) = openat(at, name.as_c_str(), dir_flags(), Mode::empty()) else { continue };
            self.visit(below, &child, depth + 1, prune, cancel)?;
        }
        Ok(())
    }
}

/// Walks the tree at `root`, not entering what `prune` names.
pub(crate) fn walk(tree: &Tree, root: &Path, prune: &dyn Fn(&[u8]) -> bool, bounds: Bounds, cancel: &AtomicBool) -> Result<Found> {
    let mut walker = Walker { tree, root, bounds, found: Found::default(), seen: 0 };
    if let Ok(top) = tree.open_dir(b"") {
        walker.visit(top, b"", 0, prune, cancel)?;
    }
    Ok(walker.ordered())
}
