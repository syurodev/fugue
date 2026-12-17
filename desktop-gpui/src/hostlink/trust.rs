//! The trust rules of the Go client, run before a single byte is sent (ES-05). They are ported from
//! `pkg/client`: `trustPrivate` (`trust_unix.go:14`), `openTrustedDiscoveryFile` (`trust_unix.go:23`),
//! `validateSocket` (`socket_trust_unix.go:28`) and `validatePeer` / `checkPeer`
//! (`socket_trust_unix.go:47`, `socket_trust_linux.go:12`). Every failure closes: the caller gets an
//! `Untrusted` error and sends nothing.

use std::fs::File;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{fstat, lstat, open, openat, stat, FileType, Mode, OFlags, Stat};
use rustix::io::Errno;
use rustix::process::getuid;
use tokio::net::UnixStream;

use super::error::{LinkError, UntrustedReason};

const HOST_FILE_NAME: &str = "host.json";
/// The most `host.json` may hold; the TS hostlink and the Go client cap the read at the same size.
pub const MAX_HOST_FILE_BYTES: u64 = 64 * 1024;
const GROUP_OTHER: u32 = 0o077;

fn is_mine(st: &Stat) -> bool {
    st.st_uid == getuid().as_raw()
}

fn file_type(st: &Stat) -> FileType {
    FileType::from_raw_mode(st.st_mode)
}

/// `trustPrivate`: owned by the current user, no group or other bits, and the expected kind.
fn check_private(st: &Stat, directory: bool) -> Result<(), UntrustedReason> {
    let kind_ok = if directory { file_type(st) == FileType::Directory } else { file_type(st) == FileType::RegularFile };
    if !is_mine(st) || st.st_mode & GROUP_OTHER != 0 || !kind_ok {
        return Err(if directory { UntrustedReason::NotPrivateDirectory } else { UntrustedReason::NotPrivateFile });
    }
    Ok(())
}

fn platform_supported() -> Result<(), LinkError> {
    // The Go client has the same two platforms; the peer check below is the part that differs by OS.
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        Ok(())
    } else {
        Err(LinkError::Untrusted(UntrustedReason::UnsupportedPlatform))
    }
}

/// Opens `<data_dir>/host.json` the way `openTrustedDiscoveryFile` does: the directory is opened without
/// following a final symlink and judged by the opened object, then the file is opened relative to that
/// directory, again without following a symlink, so what is checked is what is read.
pub fn read_trusted_host_file(data_dir: &Path) -> Result<Vec<u8>, LinkError> {
    platform_supported()?;
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir: OwnedFd = open(data_dir, dir_flags, Mode::empty()).map_err(|err| open_error(err, true))?;
    let dir_stat = fstat(&dir).map_err(|_| LinkError::Discovery("cannot stat the host directory"))?;
    check_private(&dir_stat, true).map_err(LinkError::Untrusted)?;
    let file_flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = openat(&dir, HOST_FILE_NAME, file_flags, Mode::empty()).map_err(|err| open_error(err, false))?;
    let file_stat = fstat(&fd).map_err(|_| LinkError::Discovery("cannot stat the host discovery file"))?;
    check_private(&file_stat, false).map_err(LinkError::Untrusted)?;
    let mut data = Vec::new();
    // One byte past the cap tells "exactly at the cap" from "too large".
    File::from(fd)
        .take(MAX_HOST_FILE_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|_| LinkError::Discovery("cannot read the host discovery file"))?;
    if data.len() as u64 > MAX_HOST_FILE_BYTES {
        return Err(LinkError::Untrusted(UntrustedReason::TooLarge));
    }
    Ok(data)
}

fn open_error(err: Errno, directory: bool) -> LinkError {
    match err {
        Errno::NOENT => LinkError::NotRunning,
        // O_NOFOLLOW reports a symlink as LOOP, and O_DIRECTORY|O_NOFOLLOW may report it as NOTDIR.
        Errno::LOOP => LinkError::Untrusted(UntrustedReason::Symlink),
        Errno::NOTDIR if directory => LinkError::Untrusted(UntrustedReason::NotPrivateDirectory),
        _ => LinkError::Discovery("cannot open the host discovery"),
    }
}

/// `validateSocket`: the socket's directory (found through `stat`, as Go's `os.Stat` does) is private and
/// ours, and the socket itself (`lstat`, so a symlink is refused) is a socket owned by us with no group or
/// other bits.
fn validate_socket(path: &Path) -> Result<(), LinkError> {
    if !path.is_absolute() {
        return Err(LinkError::Untrusted(UntrustedReason::NotPrivateSocket));
    }
    let dir = path.parent().ok_or(LinkError::Untrusted(UntrustedReason::NotPrivateSocket))?;
    let dir_stat = stat(dir).map_err(|err| {
        if err == Errno::NOENT {
            LinkError::NotRunning
        } else {
            LinkError::Discovery("cannot stat the socket directory")
        }
    })?;
    check_private(&dir_stat, true).map_err(LinkError::Untrusted)?;
    let socket_stat =
        lstat(path)
            .map_err(|err| if err == Errno::NOENT { LinkError::NotRunning } else { LinkError::Discovery("cannot stat the socket") })?;
    if file_type(&socket_stat) == FileType::Symlink {
        return Err(LinkError::Untrusted(UntrustedReason::Symlink));
    }
    if file_type(&socket_stat) != FileType::Socket || !is_mine(&socket_stat) || socket_stat.st_mode & GROUP_OTHER != 0 {
        return Err(LinkError::Untrusted(UntrustedReason::NotPrivateSocket));
    }
    Ok(())
}

/// `dialTrustedSocket`: validate the path, connect, then require the peer to run as our uid (`SO_PEERCRED`
/// on Linux, `getpeereid` on macOS, through the tokio call). The caller sends nothing before this returns.
pub async fn dial_trusted(path: &Path) -> Result<UnixStream, LinkError> {
    platform_supported()?;
    validate_socket(path)?;
    let stream = UnixStream::connect(path).await.map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => LinkError::NotRunning,
        _ => LinkError::Unavailable,
    })?;
    let cred = stream.peer_cred().map_err(|_| LinkError::Untrusted(UntrustedReason::ForeignPeer))?;
    if cred.uid() != getuid().as_raw() {
        return Err(LinkError::Untrusted(UntrustedReason::ForeignPeer));
    }
    Ok(stream)
}
