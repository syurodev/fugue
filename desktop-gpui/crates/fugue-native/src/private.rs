//! Private files and directories: the checks of `hostLog.ts` and `background.ts`. A private directory is a real
//! directory (never a link), owned by the user, mode 0700; a private file is a regular file, owned by the user,
//! mode 0600. They are opened without following a final link, and judged by the opened object.

use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

use rustix::fs::OFlags;

use super::error::StartError;

pub const S_IFMT: u32 = 0o170_000;
pub const S_IFDIR: u32 = 0o040_000;
pub const S_IFREG: u32 = 0o100_000;
pub const S_IFLNK: u32 = 0o120_000;

pub fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

pub fn nofollow() -> i32 {
    OFlags::NOFOLLOW.bits() as i32
}

fn untrusted(path: &Path, what: &str) -> StartError {
    StartError::Untrusted(format!("{} {what}", path.display()))
}

/// Checks the opened object: the expected kind, owned by `uid`, exactly mode 0700 (directory) or 0600 (file).
pub fn check_private(meta: &Metadata, uid: u32, directory: bool, path: &Path) -> Result<(), StartError> {
    let kind = meta.mode() & S_IFMT;
    let (want_kind, want_perm) = if directory { (S_IFDIR, 0o700) } else { (S_IFREG, 0o600) };
    if kind != want_kind || meta.uid() != uid || meta.mode() & 0o777 != want_perm {
        return Err(untrusted(path, &format!("must be owned by you with mode {want_perm:o}")));
    }
    Ok(())
}

/// Makes `dir` exist as a private real directory owned by `uid` with mode 0700.
pub fn ensure_private_dir(dir: &Path, uid: u32) -> Result<(), StartError> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| untrusted(dir, &format!("cannot be created ({})", e.kind())))?;
    let flags = (OFlags::DIRECTORY | OFlags::NOFOLLOW).bits() as i32;
    let file = match OpenOptions::new().read(true).custom_flags(flags).open(dir) {
        Ok(file) => file,
        Err(_) => {
            let linked = fs::symlink_metadata(dir).map(|m| m.mode() & S_IFMT == S_IFLNK).unwrap_or(false);
            return Err(untrusted(dir, if linked { "is a symlink" } else { "is not a private directory" }));
        }
    };
    let meta = file.metadata().map_err(|_| untrusted(dir, "cannot be inspected"))?;
    check_private(&meta, uid, true, dir)
}

/// Opens `path` for reading without following a final link and without blocking on a FIFO (the opened object is
/// judged afterwards and a FIFO fails the kind check). `Ok(None)` when it does not exist; a link is refused.
pub fn open_nofollow_read(path: &Path) -> Result<Option<File>, StartError> {
    let flags = nofollow() | OFlags::NONBLOCK.bits() as i32;
    match OpenOptions::new().read(true).custom_flags(flags).open(path) {
        Ok(file) => Ok(Some(file)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) if err.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => Err(untrusted(path, "is a symlink")),
        Err(err) => Err(untrusted(path, &format!("cannot be opened ({})", err.kind()))),
    }
}

/// Creates a new 0600 file that must not exist, without following a link.
pub fn create_new_private(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(nofollow()).open(path)
}
