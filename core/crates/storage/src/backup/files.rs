//! The files of the copies: private from their creation, never through a symlink.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};
use rustix::fs::OFlags;

/// Where the accepted configuration copies are, under the data directory and under a copy of it.
const WORKSPACES: &str = "workspaces";
const ACCEPTED: &str = "accepted.toml";
/// Far above any configuration file, so that one read is bounded.
const ACCEPTED_MAX: u64 = 4 << 20;

fn failed(what: &str, path: &Path, err: io::Error) -> Error {
    Error::wrap(Code::Internal, format!("{what} {}", path.display()), err)
}

/// Creates `dir` with mode `0700` when missing; then it must be a directory, not a link to one,
/// of this user with that mode. The name of one it created is flushed: a flush of the directory
/// itself keeps what is in it, not its own name. One whose name cannot be flushed is removed
/// again: the next call would find it and leave it so.
pub(super) fn private_dir(dir: &Path) -> Result<(), Error> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => dir.parent().map_or(Ok(()), sync).inspect_err(|_| {
            // It is new and empty. Should it stay, the first error is still the one to tell.
            let _left = fs::remove_dir(dir);
        })?,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(failed("create", dir, err)),
    }
    let found = fs::symlink_metadata(dir).map_err(|err| failed("inspect", dir, err))?;
    if !found.is_dir() || found.uid() != rustix::process::geteuid().as_raw() || found.mode() & 0o777 != 0o700 {
        return Err(Error::new(Code::FailedPrecondition, format!("{} must be a directory of this user with mode 700", dir.display())));
    }
    Ok(())
}

/// Creates the empty file `path` with mode `0600`; one that exists is an error.
pub(super) fn create(path: &Path) -> Result<File, Error> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).map_err(|err| failed("create", path, err))
}

pub(super) fn sync(path: &Path) -> Result<(), Error> {
    File::open(path).and_then(|file| file.sync_all()).map_err(|err| failed("flush", path, err))
}

/// Renames and flushes the directory that holds the new name.
pub(super) fn rename(from: &Path, to: &Path) -> Result<(), Error> {
    fs::rename(from, to).map_err(|err| failed("rename to", to, err))?;
    to.parent().map_or(Ok(()), sync)
}

/// Writes `content` at `path` as a whole: a reader sees the old file or the new one.
pub(super) fn replace(path: &Path, content: &[u8]) -> Result<(), Error> {
    let beside = path.with_extension("new");
    remove_file(&beside)?;
    let mut file = create(&beside)?;
    file.write_all(content).and_then(|()| file.sync_all()).map_err(|err| failed("write", &beside, err))?;
    rename(&beside, path)
}

pub(super) fn remove_file(path: &Path) -> Result<(), Error> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(failed("remove", path, err)),
        _ => Ok(()),
    }
}

/// Removes a directory of ours and what is in it; links in it are removed, not followed.
pub(super) fn remove_tree(path: &Path) -> Result<(), Error> {
    match fs::remove_dir_all(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(failed("remove", path, err)),
        _ => Ok(()),
    }
}

/// The names of the directories in `dir`, none when it does not exist. Links are not directories.
pub(super) fn directories(dir: &Path) -> Result<Vec<String>, Error> {
    let found = match fs::read_dir(dir) {
        Ok(found) => found,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(failed("list", dir, err)),
    };
    let mut names = Vec::new();
    for entry in found {
        let entry = entry.map_err(|err| failed("list", dir, err))?;
        if entry.file_type().map_err(|err| failed("inspect", &entry.path(), err))?.is_dir() {
            names.extend(entry.file_name().into_string().ok());
        }
    }
    Ok(names)
}

/// The regular file at `path`; `None` when there is none, or what is there is something else.
fn open_regular(path: &Path) -> Result<Option<File>, Error> {
    let flags = (OFlags::NOFOLLOW | OFlags::NONBLOCK).bits();
    let flags = i32::try_from(flags).map_err(|_| Error::new(Code::Internal, "the open flags do not fit"))?;
    let file = match OpenOptions::new().read(true).custom_flags(flags).open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        // A link.
        Err(err) if err.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => return Ok(None),
        Err(err) => return Err(failed("open", path, err)),
    };
    let found = file.metadata().map_err(|err| failed("inspect", path, err))?;
    Ok(found.is_file().then_some(file))
}

/// Gives the file at `from`, if there is one, the second name `to`: nothing is copied, so it
/// takes no room and no time, and no name is ever missing.
pub(super) fn link(from: &Path, to: &Path) -> Result<(), Error> {
    match fs::hard_link(from, to) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(failed("keep", from, err)),
        _ => Ok(()),
    }
}

/// Whether the file starts as a SQLite database does.
pub(super) fn starts_as_a_database(path: &Path) -> bool {
    let mut start = [0; 16];
    let Ok(Some(mut file)) = open_regular(path) else { return false };
    file.read_exact(&mut start).is_ok() && &start == b"SQLite format 3\0"
}

/// Whether the two paths are names of one file.
pub(super) fn same_file(one: &Path, other: &Path) -> Result<bool, Error> {
    let found = |path: &Path| match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some((found.dev(), found.ino()))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(failed("inspect", path, err)),
    };
    Ok(found(one)?.zip(found(other)?).is_some_and(|(one, other)| one == other))
}

/// The size of the file at `path`, nothing for one that is not there.
pub(super) fn size(path: &Path) -> Result<u64, Error> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(found.len()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(err) => Err(failed("inspect", path, err)),
    }
}

pub(super) fn modified(path: &Path) -> Result<SystemTime, Error> {
    fs::symlink_metadata(path).and_then(|found| found.modified()).map_err(|err| failed("inspect", path, err))
}

/// The bytes this user may still write on the disk of `dir`.
pub(super) fn free_space(dir: &Path) -> Result<u64, Error> {
    let found = rustix::fs::statvfs(dir).map_err(|err| failed("inspect the disk of", dir, err.into()))?;
    Ok(found.f_bavail.saturating_mul(found.f_frsize))
}

/// The content of a regular file; `None` when there is none, or what is there is something else.
pub(super) fn read_regular(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    let Some(file) = open_regular(path)? else { return Ok(None) };
    let mut content = Vec::new();
    file.take(ACCEPTED_MAX + 1).read_to_end(&mut content).map_err(|err| failed("read", path, err))?;
    if content.len() as u64 > ACCEPTED_MAX {
        return Err(Error::new(Code::FailedPrecondition, format!("{} is too large to copy", path.display())));
    }
    Ok(Some(content))
}

/// Copies `workspaces/<id>/accepted.toml` of `from` into `to`, and reads each copy back.
pub(super) fn copy_accepted(from: &Path, to: &Path) -> Result<(), Error> {
    for id in directories(&from.join(WORKSPACES))? {
        let Some(content) = read_regular(&from.join(WORKSPACES).join(&id).join(ACCEPTED))? else { continue };
        let dir = to.join(WORKSPACES).join(&id);
        private_dir(&to.join(WORKSPACES))?;
        private_dir(&dir)?;
        let copy = dir.join(ACCEPTED);
        replace(&copy, &content)?;
        if read_regular(&copy)?.as_deref() != Some(content.as_slice()) {
            return Err(Error::new(Code::Internal, format!("{} does not hold what was copied", copy.display())));
        }
    }
    Ok(())
}

/// Fails where [`copy_accepted`] of `from` into `to` would for what is there now. Nothing is
/// created or changed.
pub(super) fn check_accepted_targets(from: &Path, to: &Path) -> Result<(), Error> {
    for id in directories(&from.join(WORKSPACES))? {
        if read_regular(&from.join(WORKSPACES).join(&id).join(ACCEPTED))?.is_none() {
            continue;
        }
        let dir = to.join(WORKSPACES).join(&id);
        for known in [to.join(WORKSPACES), dir.clone()] {
            if fs::symlink_metadata(&known).is_ok() {
                private_dir(&known)?;
            }
        }
        // The file is written beside the old one and renamed over it.
        for name in [ACCEPTED, "accepted.new"] {
            let file = dir.join(name);
            if fs::symlink_metadata(&file).is_ok_and(|found| found.is_dir()) {
                return Err(Error::new(Code::FailedPrecondition, format!("{} is a directory", file.display())));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::tests::TempDir;

    /// The parent may not be opened to flush it, so a call that must flush the new name says so,
    /// and leaves nothing that a later call would take as already there. One that made nothing
    /// has nothing to flush.
    #[test]
    fn the_name_of_a_directory_it_made_is_flushed() {
        let dir = TempDir::new();
        let parent = dir.join("parent");
        private_dir(&parent).unwrap();
        let child = parent.join("child");
        let mode = |mode| fs::set_permissions(&parent, fs::Permissions::from_mode(mode)).unwrap();

        mode(0o300);
        let made = private_dir(&child);
        let left = child.exists();
        mode(0o700);
        private_dir(&child).unwrap();
        mode(0o300);
        let found = private_dir(&child);
        mode(0o700);

        assert!(made.unwrap_err().to_string().contains("flush "));
        assert!(!left, "a directory whose name was not flushed stayed");
        found.unwrap();
    }
}
