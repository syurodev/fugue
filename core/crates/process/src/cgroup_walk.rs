//! Walks of cgroup directories. A part that cannot be read makes the answer incomplete, never
//! empty.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use rustix::fd::OwnedFd;
use rustix::fs::{openat, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;

use crate::procstat::parse_procs;

/// Bounds the walk of the cgroups a vendor tree nests in its scope. A larger tree is unreadable,
/// which fails closed.
pub(crate) const MAX_SCOPE_CGROUPS: usize = 4096;

/// A cgroup directory tree. Paths are relative to its root, which is `""`.
pub(crate) trait Tree {
    /// The names of the child directories.
    fn dirs(&self, at: &Path) -> io::Result<Vec<String>>;
    fn procs(&self, at: &Path) -> io::Result<String>;
}

pub(crate) struct Disk<'a>(pub &'a Path);

impl Tree for Disk<'_> {
    fn dirs(&self, at: &Path) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(self.0.join(at))? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                names.push(entry.file_name().into_string().map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?);
            }
        }
        names.sort_unstable();
        Ok(names)
    }

    fn procs(&self, at: &Path) -> io::Result<String> {
        fs::read_to_string(self.0.join(at).join("cgroup.procs"))
    }
}

/// A file below a held directory.
pub(crate) fn read_at(dir: &OwnedFd, path: &Path) -> io::Result<String> {
    let file = openat(dir, path, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty())?;
    let mut content = String::new();
    File::from(file).read_to_string(&mut content)?;
    Ok(content)
}

/// The tree below a held directory, whatever its path names now.
pub(crate) struct Held<'a>(pub &'a OwnedFd);

impl Tree for Held<'_> {
    fn dirs(&self, at: &Path) -> io::Result<Vec<String>> {
        let at = if at.as_os_str().is_empty() { Path::new(".") } else { at };
        let dir = openat(self.0, at, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        let mut names = Vec::new();
        for entry in Dir::new(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if entry.file_type() == FileType::Directory && name != b"." && name != b".." {
                names.push(String::from_utf8(name.to_vec()).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?);
            }
        }
        names.sort_unstable();
        Ok(names)
    }

    fn procs(&self, at: &Path) -> io::Result<String> {
        read_at(self.0, &at.join("cgroup.procs"))
    }
}

/// Whether the cgroup no longer exists: not found on open, or no such device on a file opened
/// just before the removal. The kernel removes only a cgroup with no process in it.
pub(crate) fn removed(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::NotFound || Errno::from_io_error(err) == Some(Errno::NODEV)
}

/// Every process of the tree and of the cgroups nested in it (`cgroup.procs` names only direct
/// members). With an error it still returns what it could list.
pub(crate) fn list_procs(tree: &dyn Tree) -> (Vec<i32>, Option<String>) {
    let mut pids = Vec::new();
    let mut unread = None;
    let mut pending = vec![PathBuf::new()];
    let mut visited = 0;
    while let Some(at) = pending.pop() {
        visited += 1;
        if visited > MAX_SCOPE_CGROUPS {
            unread = Some(format!("more than {MAX_SCOPE_CGROUPS} cgroups"));
            break;
        }
        match tree.procs(&at) {
            Ok(content) => match parse_procs(&content) {
                Some(own) => pids.extend(own),
                None => unread = Some("malformed cgroup.procs".to_owned()),
            },
            Err(err) if removed(&err) => {}
            // A threaded cgroup cannot list its members: the cgroup above it that heads the
            // thread tree lists them. The root has none above it here.
            Err(err) if !at.as_os_str().is_empty() && Errno::from_io_error(&err) == Some(Errno::OPNOTSUPP) => {}
            Err(err) => unread = Some(format!("read cgroup.procs: {}", err.kind())),
        }
        match tree.dirs(&at) {
            Ok(names) => pending.extend(names.iter().rev().map(|name| at.join(name))),
            Err(err) if removed(&err) => {}
            Err(err) => unread = Some(format!("list a cgroup: {}", err.kind())),
        }
    }
    (pids, unread)
}

/// Every directory named `unit` in the tree, and whether the whole tree was read.
pub(crate) fn find_unit(tree: &dyn Tree, unit: &str) -> (Vec<PathBuf>, bool) {
    let mut matches = Vec::new();
    let mut complete = true;
    let mut pending = vec![PathBuf::new()];
    while let Some(at) = pending.pop() {
        match tree.dirs(&at) {
            Ok(names) => {
                for name in names.iter().rev() {
                    if name == unit {
                        matches.push(at.join(name));
                    } else {
                        pending.push(at.join(name));
                    }
                }
            }
            // A cgroup removed during the walk had no process and no child, so it cannot have
            // hidden the unit. A missing root is not that.
            Err(err) if !at.as_os_str().is_empty() && removed(&err) => {}
            Err(_) => complete = false,
        }
    }
    (matches, complete)
}
