//! The repository the user's own git would use for a work tree, found by looking, not by running
//! git there. A `.git` file is followed only to a linked working tree that points back, or to the
//! git directory of a submodule of a repository above; anything else is left unread.

use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{openat, FileType, Mode, OFlags, CWD};

use crate::exclude::Protected;
use crate::walk::pointer;

/// The most bytes read of a `.git`, `commondir` or `gitdir` file.
const MAX_POINTER: u64 = 4096;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Enclosing {
    /// The top of the repository, or the work tree when there is none.
    pub(crate) base: PathBuf,
    /// The work tree below `base`, empty when they are one.
    pub(crate) prefix: Vec<u8>,
    /// Where the index of this working tree is.
    pub(crate) git_dir: Option<PathBuf>,
    /// Where `info/exclude` is.
    pub(crate) common: Option<PathBuf>,
    /// There is a `.git` that is not followed: what it tracks and excludes is unknown.
    pub(crate) unknown: bool,
}

impl Enclosing {
    pub(crate) fn none(work_tree: &Path) -> Self {
        Self { base: work_tree.to_path_buf(), prefix: Vec::new(), git_dir: None, common: None, unknown: false }
    }
}

/// The bytes of the regular file at `path`, `None` when there is none. A FIFO, a device or a file
/// over `max` is an error, without blocking.
pub(crate) fn small(path: &Path, follow: bool, max: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    if !follow {
        flags |= OFlags::NOFOLLOW;
    }
    let fd = match openat(CWD, path, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT | rustix::io::Errno::NOTDIR) => return Ok(None),
        Err(rustix::io::Errno::LOOP) if !follow => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    if FileType::from_raw_mode(rustix::fs::fstat(&fd)?.st_mode) != FileType::RegularFile {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let mut data = Vec::new();
    std::fs::File::from(fd).take(max.saturating_add(1)).read_to_end(&mut data)?;
    if data.len() as u64 > max {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(Some(data))
}

fn line(path: &Path) -> Option<PathBuf> {
    let raw = small(path, false, MAX_POINTER).ok()??;
    let raw = raw.strip_suffix(b"\n").unwrap_or(&raw);
    (!raw.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(raw)))
}

/// The common directory of the linked working tree whose git directory is `target` and whose
/// `.git` file is `dot`: `None` when the two do not name each other.
pub(crate) fn linked_worktree(target: &Path, dot: &Path) -> Option<PathBuf> {
    let target = std::fs::canonicalize(target).ok()?;
    let common = std::fs::canonicalize(target.join(line(&target.join("commondir"))?)).ok()?;
    let back = std::fs::canonicalize(line(&target.join("gitdir"))?).ok()?;
    let own = target.parent() == Some(&common.join("worktrees")) && back == std::fs::canonicalize(dot).ok()?;
    own.then_some(common)
}

/// The git directory and the common directory a `.git` file of `base` leads to.
fn linked(base: &Path, dot: &Path, protected: &Protected) -> Option<(PathBuf, PathBuf)> {
    let raw = small(dot, false, MAX_POINTER).ok()??;
    let target = std::fs::canonicalize(pointer(base, &raw)?).ok()?;
    if protected.covers(&target) {
        return None;
    }
    if target.join("commondir").is_file() {
        let common = linked_worktree(&target, dot)?;
        return (!protected.covers(&common)).then_some((target, common));
    }
    let submodule = base.ancestors().skip(1).any(|above| target.starts_with(above.join(".git/modules")));
    submodule.then(|| (target.clone(), target))
}

/// Whether git would take the directory `dot` as a repository.
fn holds_repository(dot: &Path) -> bool {
    dot.join("HEAD").is_file() && dot.join("objects").is_dir() && dot.join("refs").is_dir()
}

/// The nearest directory at or above `work_tree` that git would take as its repository.
pub(crate) fn enclosing(work_tree: &Path, protected: &Protected) -> Enclosing {
    owned_by(work_tree, protected, std::fs::metadata(work_tree).map(|meta| meta.uid()).ok())
}

/// [`enclosing`] for the owner of the work tree. A repository of another owner is passed over, but
/// git uses it where the user says it is safe, so what it tracks and excludes is then unknown.
pub(crate) fn owned_by(work_tree: &Path, protected: &Protected, owner: Option<u32>) -> Enclosing {
    let mut foreign = false;
    for base in work_tree.ancestors() {
        let dot = base.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&dot) else { continue };
        // Git passes over a directory that holds no repository.
        if meta.is_dir() && !holds_repository(&dot) {
            continue;
        }
        if Some(meta.uid()) != owner {
            foreign = true;
            continue;
        }
        let dirs = if protected.covers(&dot) {
            None
        } else if meta.is_dir() {
            Some((dot.clone(), dot))
        } else if meta.is_file() {
            linked(base, &dot, protected)
        } else {
            None
        };
        let prefix = work_tree.strip_prefix(base).map(|rel| rel.as_os_str().as_bytes().to_vec()).unwrap_or_default();
        let unknown = foreign || dirs.is_none();
        let (git_dir, common) = dirs.map_or((None, None), |(git, common)| (Some(git), Some(common)));
        return Enclosing { base: base.to_path_buf(), prefix, git_dir, common, unknown };
    }
    Enclosing { unknown: foreign, ..Enclosing::none(work_tree) }
}
