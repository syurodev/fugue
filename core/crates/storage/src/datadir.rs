//! The data directory: canonical, private, on a local filesystem, and held open so that every file
//! inside it is opened relative to the directory that was checked.

use std::fs::DirBuilder;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use fugue_platform::errcode::{Code, Error};
use rustix::fs::{fchmod, fstat, fstatfs, openat, statat, AtFlags, FileType, Mode, OFlags, Stat, CWD};
use rustix::io::Errno;

const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;
const NOT_REGULAR: &str = "is not a regular file";

pub(crate) struct DataDir {
    path: PathBuf,
    fd: OwnedFd,
}

fn io_error(what: &str, path: &Path, err: impl Into<io::Error>) -> Error {
    Error::wrap(Code::Internal, format!("{what} {}", path.display()), err.into())
}

fn refused(path: &Path, why: &str) -> Error {
    Error::new(Code::FailedPrecondition, format!("{} {why}", path.display()))
}

impl DataDir {
    /// Creates `dir` with mode `0700` when missing, resolves its symlinks, and refuses a directory
    /// that belongs to another user, has another mode or is on a network filesystem.
    pub(crate) fn open(dir: &Path) -> Result<Self, Error> {
        Self::open_on(dir, check_local_filesystem)
    }

    pub(crate) fn open_on(dir: &Path, check_filesystem: fn(&OwnedFd, &Path) -> Result<(), Error>) -> Result<Self, Error> {
        if dir.to_str().is_some_and(|text| text.trim().is_empty()) {
            return Err(Error::new(Code::InvalidArgument, "data directory is required"));
        }
        DirBuilder::new().recursive(true).mode(DIR_MODE).create(dir).map_err(|err| io_error("create data directory", dir, err))?;
        let path = dir.canonicalize().map_err(|err| io_error("resolve data directory", dir, err))?;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = openat(CWD, &path, flags, Mode::empty()).map_err(|err| io_error("open data directory", &path, err))?;
        let stat = fstat(&fd).map_err(|err| io_error("stat data directory", &path, err))?;
        if stat.st_uid != euid() {
            return Err(refused(&path, "is not owned by the current user"));
        }
        // As the Go host compares: the setgid bit a directory inherits is not a permission.
        if permissions(&stat) != DIR_MODE {
            return Err(refused(&path, "must have mode 700"));
        }
        check_filesystem(&fd, &path)?;
        Ok(Self { path, fd })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Opens the file `name` of the directory, creating it, and makes it mode `0600`. A symlink,
    /// anything that is not a regular file and another user's file are refused.
    pub(crate) fn open_private_file(&self, name: &str) -> Result<(OwnedFd, Stat), Error> {
        let path = self.path.join(name);
        // NONBLOCK: a FIFO planted under the name must fail the type check, not stall the open.
        let flags = OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let mode = Mode::from_raw_mode(FILE_MODE as _);
        let fd = openat(&self.fd, name, flags, mode).map_err(|err| match err {
            // A symlink, and a directory opened for writing.
            Errno::LOOP | Errno::ISDIR => refused(&path, NOT_REGULAR),
            err => io_error("open", &path, err),
        })?;
        let stat = fstat(&fd).map_err(|err| io_error("stat", &path, err))?;
        self.check_file(name, &stat)?;
        fchmod(&fd, mode).map_err(|err| io_error("restrict the permissions of", &path, err))?;
        Ok((fd, stat))
    }

    /// [`DataDir::open_private_file`] for a file that may be absent: nothing is created. Only for
    /// a database that no connection of this process has open yet, since closing the descriptor
    /// drops the process's locks on the file.
    pub(crate) fn restrict_if_present(&self, name: &str) -> Result<(), Error> {
        if self.inspect(name)?.is_none() {
            return Ok(());
        }
        let path = self.path.join(name);
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let fd = match openat(&self.fd, name, flags, Mode::empty()) {
            Ok(fd) => fd,
            // Gone since it was looked at: another program that closed the database removed it.
            Err(Errno::NOENT) => return Ok(()),
            Err(err) => return Err(io_error("open", &path, err)),
        };
        let stat = fstat(&fd).map_err(|err| io_error("stat", &path, err))?;
        self.check_file(name, &stat)?;
        fchmod(&fd, Mode::from_raw_mode(FILE_MODE as _)).map_err(|err| io_error("restrict the permissions of", &path, err))
    }

    /// The same checks for a file that may be absent, without opening it: closing any descriptor
    /// of a database drops the process's SQLite locks on it.
    pub(crate) fn inspect(&self, name: &str) -> Result<Option<Stat>, Error> {
        match statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => self.check_file(name, &stat).map(|()| Some(stat)),
            Err(Errno::NOENT) => Ok(None),
            Err(err) => Err(io_error("inspect", &self.path.join(name), err)),
        }
    }

    /// What the path of `name` names now, by the whole path as SQLite resolves it, not through
    /// the held directory.
    pub(crate) fn identity_by_path(&self, name: &str) -> Result<(u64, u64), Error> {
        let path = self.path.join(name);
        let stat = statat(CWD, &path, AtFlags::SYMLINK_NOFOLLOW).map_err(|err| io_error("inspect", &path, err))?;
        Ok(identity(&stat))
    }

    fn check_file(&self, name: &str, stat: &Stat) -> Result<(), Error> {
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(refused(&self.path.join(name), NOT_REGULAR));
        }
        if stat.st_uid != euid() {
            return Err(refused(&self.path.join(name), "is not owned by the current user"));
        }
        Ok(())
    }
}

/// Device and inode.
#[allow(clippy::useless_conversion, clippy::unnecessary_cast)] // Their widths differ on macOS.
pub(crate) fn identity(stat: &Stat) -> (u64, u64) {
    (stat.st_dev as u64, stat.st_ino as u64)
}

fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[allow(clippy::useless_conversion)] // `st_mode` is 16 bits wide on macOS.
fn permissions(stat: &Stat) -> u32 {
    u32::from(stat.st_mode) & 0o777
}

fn network_refusal(path: &Path, name: &str) -> Error {
    refused(path, &format!("is on an unsupported network filesystem ({name})"))
}

#[cfg(target_os = "linux")]
fn check_local_filesystem(dir: &OwnedFd, path: &Path) -> Result<(), Error> {
    let stat = fstatfs(dir).map_err(|err| io_error("statfs data directory", path, err))?;
    match network_filesystem_magic(stat.f_type) {
        Some(name) => Err(network_refusal(path, name)),
        None => Ok(()),
    }
}

/// The `statfs` magic numbers of the network filesystems the Go host refuses.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn network_filesystem_magic(magic: i64) -> Option<&'static str> {
    Some(match magic {
        0x6969 => "nfs",
        0x6e66_7364 => "nfsd",
        0x517b => "smb",
        0xff53_4d42 => "cifs",
        0xfe53_4d42 => "smb2",
        0x5346_414f => "afp",
        0x00c3_6400 => "ceph",
        0x4750_4653 => "gpfs",
        0x0bd0_0bd0 => "lustre",
        0x7375_7245 => "coda",
        0x1983_0326 => "fhgfs",
        _ => return None,
    })
}

#[cfg(target_os = "macos")]
fn check_local_filesystem(dir: &OwnedFd, path: &Path) -> Result<(), Error> {
    /// `MNT_LOCAL` of `<sys/mount.h>`.
    const MNT_LOCAL: u32 = 0x1000;
    let stat = fstatfs(dir).map_err(|err| io_error("statfs data directory", path, err))?;
    let name: Vec<u8> = stat.f_fstypename.iter().map(|&byte| byte as u8).take_while(|&byte| byte != 0).collect();
    let name = String::from_utf8_lossy(&name);
    if stat.f_flags & MNT_LOCAL == 0 || is_network_filesystem_name(&name) {
        return Err(network_refusal(path, &name));
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn is_network_filesystem_name(name: &str) -> bool {
    const NAMES: [&str; 14] =
        ["nfs", "nfs4", "nfsd", "smb", "smbfs", "cifs", "smb2", "afp", "afpfs", "webdav", "ceph", "coda", "lustre", "gpfs"];
    let name = name.trim().to_ascii_lowercase();
    name == "fhgfs" || NAMES.contains(&name.as_str())
}
