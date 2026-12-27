//! A directory nothing is read outside of, as Go's `os.Root`: a relative path is walked one part
//! at a time from the open directory, a symbolic link is followed only while it stays inside (an
//! absolute one never does), and `..` cannot climb above it. A link swapped in after a check
//! leads nowhere else, because each part is opened without following.

use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{fstat, open, openat, readlinkat, statat, AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;

/// The most links one path goes through.
const MAX_LINKS: usize = 8;
/// The most directories one path holds open at a time: a link can name thousands.
const MAX_DEPTH: usize = 128;

/// What a path names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Directory,
    Link,
    Other,
}

struct Found {
    dir: OwnedFd,
    name: Vec<u8>,
    kind: Kind,
}

pub(super) struct Root(OwnedFd);

fn kind_of(mode: rustix::fs::RawMode) -> Kind {
    match FileType::from_raw_mode(mode) {
        FileType::Directory => Kind::Directory,
        FileType::Symlink => Kind::Link,
        _ => Kind::Other,
    }
}

fn escapes() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "the path leaves the directory")
}

impl Root {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        Ok(Self(open(path, flags, Mode::empty())?))
    }

    /// Finds what `path` names. A link at its end is followed only with `follow`.
    fn walk(&self, path: &[u8], follow: bool) -> io::Result<Found> {
        if path.is_empty() || path.starts_with(b"/") {
            return Err(escapes());
        }
        let split =
            |text: &[u8]| -> Vec<Vec<u8>> { text.split(|b| *b == b'/').filter(|part| !part.is_empty()).map(<[u8]>::to_vec).collect() };
        let mut must_be_directory = path.ends_with(b"/");
        let mut parts: VecDeque<Vec<u8>> = split(path).into();
        let mut walked: Vec<OwnedFd> = Vec::new();
        let mut links = 0;
        while let Some(part) = parts.pop_front() {
            if part == b"." {
                continue;
            }
            if part == b".." {
                walked.pop().ok_or_else(escapes)?;
                continue;
            }
            let dir = walked.last().unwrap_or(&self.0);
            let kind = kind_of(statat(dir, part.as_slice(), AtFlags::SYMLINK_NOFOLLOW)?.st_mode);
            let last = parts.is_empty();
            if kind == Kind::Link && (!last || follow) {
                links += 1;
                if links > MAX_LINKS {
                    return Err(Errno::LOOP.into());
                }
                let target = readlinkat(dir, part.as_slice(), Vec::new())?.into_bytes();
                if target.is_empty() || target.starts_with(b"/") {
                    return Err(escapes());
                }
                must_be_directory |= last && target.ends_with(b"/");
                for part in split(&target).into_iter().rev() {
                    parts.push_front(part);
                }
                continue;
            }
            if last {
                if must_be_directory && kind != Kind::Directory {
                    return Err(Errno::NOTDIR.into());
                }
                return Ok(Found { dir: dir.try_clone()?, name: part, kind });
            }
            let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let next = openat(dir, part.as_slice(), flags, Mode::empty())?;
            if walked.len() == MAX_DEPTH {
                return Err(Errno::NAMETOOLONG.into());
            }
            walked.push(next);
        }
        // The path ended in `.` or `..`: it names the directory the walk stands in.
        let dir = walked.last().unwrap_or(&self.0);
        let kind = kind_of(fstat(dir)?.st_mode);
        Ok(Found { dir: dir.try_clone()?, name: b".".to_vec(), kind })
    }

    /// What `path` names, following links.
    pub(super) fn stat(&self, path: &[u8]) -> io::Result<Kind> {
        Ok(self.walk(path, true)?.kind)
    }

    /// What `path` names, without following a link at its end.
    pub(super) fn lstat(&self, path: &[u8]) -> io::Result<Kind> {
        Ok(self.walk(path, false)?.kind)
    }

    fn open_found(&self, path: &[u8], flags: OFlags) -> io::Result<OwnedFd> {
        let found = self.walk(path, true)?;
        let flags = flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        Ok(openat(&found.dir, found.name.as_slice(), flags, Mode::empty())?)
    }

    /// Opens `path` to read. It never blocks on a pipe; the caller checks what was opened.
    pub(super) fn open_file(&self, path: &[u8]) -> io::Result<File> {
        self.open_found(path, OFlags::RDONLY).map(File::from)
    }

    /// The names in the directory `path`, sorted, or `None` when it holds more than `limit`.
    pub(super) fn names(&self, path: &[u8], limit: usize) -> io::Result<Option<Vec<Vec<u8>>>> {
        let dir = self.open_found(path, OFlags::RDONLY | OFlags::DIRECTORY)?;
        let mut names = Vec::new();
        for entry in Dir::new(dir)? {
            let name = entry?.file_name().to_bytes().to_vec();
            if name == b"." || name == b".." {
                continue;
            }
            if names.len() == limit {
                return Ok(None);
            }
            names.push(name);
        }
        names.sort_unstable();
        Ok(Some(names))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use rustix::io::Errno;

    use super::{Kind, Root, MAX_DEPTH};

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_walk_holds_a_bounded_number_of_directories() {
        let dir = Dir(std::env::temp_dir().join(format!("fugue-ssh-depth-{}", std::process::id())));
        let deepest = vec!["d"; MAX_DEPTH + 2].join("/");
        fs::create_dir_all(dir.0.join(&deepest)).unwrap();
        let root = Root::open(&dir.0).unwrap();
        let within = vec!["d"; MAX_DEPTH + 1].join("/");
        assert_eq!(root.stat(within.as_bytes()).unwrap(), Kind::Directory);
        let beyond = root.stat(deepest.as_bytes()).unwrap_err();
        assert_eq!(beyond.raw_os_error(), Some(Errno::NAMETOOLONG.raw_os_error()));
    }
}
