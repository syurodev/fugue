//! Safe export path validation and directory-relative file operations via `rustix`.
//!
//! Opens the resolved parent directory once and performs every inspect, create-new, link, rename,
//! and unlink relative to that directory descriptor so path traversal and symlink escapes cannot
//! race after validation.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use rustix::fd::OwnedFd;
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;

use crate::model::MAX_PATH_BYTES;

/// Resolved export destination anchored to an open parent directory descriptor.
pub(crate) struct ExportTarget {
    pub(crate) dir_fd: Arc<OwnedFd>,
    pub(crate) base: String,
    pub(crate) exists: bool,
}

/// Removes the temporary export file on drop unless disarmed after a successful rename or explicit
/// cleanup.
pub(crate) struct TempFileGuard {
    dir_fd: Arc<OwnedFd>,
    name: String,
    armed: bool,
}

impl TempFileGuard {
    pub(crate) fn cleanup(&mut self) -> Result<(), Errno> {
        if !self.armed {
            return Ok(());
        }
        self.armed = false;
        match fs::unlinkat(&self.dir_fd, self.name.as_str(), AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(err) => Err(err),
        }
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::unlinkat(&self.dir_fd, self.name.as_str(), AtFlags::empty());
        }
    }
}

pub(crate) fn bad_export_path(why: &str) -> Error {
    Error::new(Code::DatabaseExportPathInvalid, format!("the export path is not allowed: {why}"))
}

/// Validates the text of `path` and splits it into its parent directory and file name.
fn split_export_path(path: &str) -> Result<(&str, &str), Error> {
    if path.is_empty() || path.len() > MAX_PATH_BYTES || path.as_bytes().contains(&0) {
        return Err(bad_export_path("the path is empty, too long or malformed"));
    }
    if !path.starts_with('/') || path == "/" || path.ends_with('/') || path.contains("//") {
        return Err(bad_export_path("the path must be absolute and clean"));
    }
    if path[1..].split('/').any(|seg| seg == "." || seg == "..") {
        return Err(bad_export_path("the path must be absolute and clean"));
    }
    let idx = path.rfind('/').ok_or_else(|| bad_export_path("the path must be absolute and clean"))?;
    let parent = if idx == 0 { "/" } else { &path[..idx] };
    let base = &path[idx + 1..];
    if base.is_empty() || base == "." || base == ".." {
        return Err(bad_export_path("the path must be absolute and clean"));
    }
    Ok((parent, base))
}

/// Checks an export path, resolves its parent directory symlinks once, opens that directory handle,
/// and inspects the destination entry relative to the open descriptor.
pub(crate) fn resolve_export_path(path: &str) -> Result<ExportTarget, Error> {
    let (parent, base) = split_export_path(path)?;
    let real_dir = std::fs::canonicalize(parent).map_err(|_| bad_export_path("the directory does not exist"))?;
    let dir_fd = fs::open(&real_dir, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())
        .map_err(|_| bad_export_path("the parent is not a directory"))?;
    let exists = inspect_target(&dir_fd, &real_dir, base)?;
    Ok(ExportTarget { dir_fd: Arc::new(dir_fd), base: base.to_owned(), exists })
}

fn inspect_target(dir_fd: &OwnedFd, real_dir: &Path, base: &str) -> Result<bool, Error> {
    let stat = match fs::statat(dir_fd, base, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(false),
        Err(_) => return Err(bad_export_path("the file cannot be inspected")),
    };
    let kind = FileType::from_raw_mode(stat.st_mode);
    match kind {
        FileType::RegularFile => Ok(true),
        FileType::Symlink => {
            let target = std::fs::canonicalize(real_dir.join(base))
                .map_err(|_| bad_export_path("the file is a symlink pointing outside the directory"))?;
            if target == real_dir || !target.starts_with(real_dir) {
                return Err(bad_export_path("the file is a symlink pointing outside the directory"));
            }
            let target_stat = fs::lstat(&target).map_err(|_| bad_export_path("the file cannot be inspected"))?;
            if FileType::from_raw_mode(target_stat.st_mode) != FileType::RegularFile {
                return Err(bad_export_path("the file is a directory, a device or another special file"));
            }
            Ok(true)
        }
        _ => Err(bad_export_path("the file is a directory, a device or another special file")),
    }
}

/// Creates a new `0600` temporary file `.fugue-export-<tmp_id>` in the anchored directory without
/// following symlinks.
pub(crate) fn open_temp_file(target: &ExportTarget, tmp_id: &str) -> Result<(File, TempFileGuard), Error> {
    let name = format!(".fugue-export-{tmp_id}");
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mode = Mode::from_raw_mode(0o600);
    let fd = fs::openat(&target.dir_fd, name.as_str(), flags, mode)
        .map_err(|_| bad_export_path("the file cannot be created in the directory"))?;
    let guard = TempFileGuard { dir_fd: Arc::clone(&target.dir_fd), name, armed: true };
    Ok((File::from(fd), guard))
}

/// Moves the flushed, synced temporary file into its final name relative to `target.dir_fd`.
/// Without `overwrite`, uses `linkat` so a file that appeared meanwhile survives and returns
/// `database.export_exists`.
pub(crate) fn place_temp_file(target: &ExportTarget, guard: &mut TempFileGuard, overwrite: bool) -> Result<(), Error> {
    if overwrite {
        fs::renameat(&target.dir_fd, guard.name.as_str(), &target.dir_fd, target.base.as_str())
            .map_err(|_| bad_export_path("the file cannot be replaced"))?;
        guard.armed = false;
        return Ok(());
    }
    match fs::linkat(&target.dir_fd, guard.name.as_str(), &target.dir_fd, target.base.as_str(), AtFlags::empty()) {
        Ok(()) => {
            let _ = guard.cleanup();
            Ok(())
        }
        Err(Errno::EXIST) => Err(Error::new(Code::DatabaseExportExists, "the export file exists")),
        Err(_) => Err(bad_export_path("the file cannot be created")),
    }
}
