//! The files of the copies: private from their creation, never through a symlink.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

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
/// of this user with that mode.
pub(super) fn private_dir(dir: &Path) -> Result<(), Error> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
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

/// Copies the regular file `from`, if there is one, into the new file `to`.
pub(super) fn copy_raw(from: &Path, to: &Path) -> Result<(), Error> {
    let Some(mut source) = open_regular(from)? else { return Ok(()) };
    let mut copy = create(to)?;
    io::copy(&mut source, &mut copy).and_then(|_| copy.sync_all()).map_err(|err| failed("copy to", to, err))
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
