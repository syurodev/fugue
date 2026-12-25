//! The files of a workspace are the user's own and nobody else's. Every check and change is made
//! on the open descriptor.

use std::fs::DirBuilder;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use rustix::fs::{FileType, Mode, OFlags};

use crate::{fsys, Error, Kind, Paths, Result};

fn refused() -> Error {
    Error::new(Kind::OwnershipInvalid, "a workspace file is missing, is a link, or belongs to another user")
}

/// Checks the owner of the open file and takes every permission from others.
fn tighten(fd: &OwnedFd, want: FileType, mode: Mode) -> Result<()> {
    let stat = rustix::fs::fstat(fd).map_err(|_| refused())?;
    if fsys::kind_of(&stat) != want || stat.st_uid != rustix::process::getuid().as_raw() {
        return Err(refused());
    }
    #[allow(clippy::unnecessary_cast)]
    let have = stat.st_mode as u32 & 0o7777;
    #[allow(clippy::unnecessary_cast)]
    if have != mode.as_raw_mode() as u32 {
        rustix::fs::fchmod(fd, mode).map_err(|_| refused())?;
    }
    Ok(())
}

pub(super) fn check_dir(path: &Path) -> Result<OwnedFd> {
    let dir = fsys::open_dir(path).map_err(|_| refused())?;
    tighten(&dir, FileType::Directory, Mode::RWXU)?;
    Ok(dir)
}

pub(super) fn check_file(dir: &OwnedFd, name: &str, optional: bool) -> Result<()> {
    let stat = match fsys::stat_at(dir.as_fd(), name.as_ref()) {
        Err(err) if optional && err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        other => other.map_err(|_| refused())?,
    };
    if fsys::kind_of(&stat) != FileType::RegularFile {
        return Err(refused());
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = rustix::fs::openat(dir, name, flags, Mode::empty()).map_err(|_| refused())?;
    tighten(&file, FileType::RegularFile, Mode::RUSR | Mode::WUSR)
}

/// The Fugue home, the workspaces directory and everything Fugue keeps of one workspace. It
/// returns the open workspace directory.
pub(super) fn check(paths: &Paths, id: &str) -> Result<OwnedFd> {
    check_dir(&paths.fugue_home)?;
    check_dir(&paths.workspaces_dir)?;
    let dir = check_dir(&paths.workspace_dir(id))?;
    check_dir(&paths.scratch_dir(id))?;
    check_file(&dir, "fugue.toml", false)?;
    check_file(&dir, "WORKSPACE.md", false)?;
    check_file(&dir, "AGENTS.md", true)?;
    Ok(dir)
}

/// Creates `path` and what is missing above it, for the user alone.
pub(super) fn create_dirs(path: &Path) -> Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path).map_err(|_| refused())
}
