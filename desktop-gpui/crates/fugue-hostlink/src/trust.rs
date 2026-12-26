//! The trust rules of the Go client, run before a single byte is sent (ES-05). They are ported from
//! `pkg/client`: `trustPrivate` (`trust_unix.go:14`), `openTrustedDiscoveryFile` (`trust_unix.go:23`),
//! `validateSocket` (`socket_trust_unix.go:28`) and `validatePeer` / `checkPeer`
//! (`socket_trust_unix.go:47`, `socket_trust_linux.go:12`). Every failure closes: the caller gets an
//! `Untrusted` error and sends nothing.

use std::fs::File;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{fstat, lstat, open, openat, FileType, Mode, OFlags, RawMode, Stat};
use rustix::io::Errno;
use rustix::process::getuid;
use tokio::net::UnixStream;

use super::error::{LinkError, UntrustedReason};

const HOST_FILE_NAME: &str = "host.json";
/// The most `host.json` may hold; the TS hostlink and the Go client cap the read at the same size.
pub const MAX_HOST_FILE_BYTES: u64 = 64 * 1024;
const GROUP_OTHER: RawMode = 0o077;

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

/// Whether `<data_dir>/host.json` is still there. A host takes it away before it stops on purpose (a shutdown,
/// a signal, its idle grace), so a file left behind by a host that no longer answers says it died (FUG-662).
/// Nothing is read or trusted: a connection still goes through `read_trusted_host_file`.
pub fn host_file_left(data_dir: &Path) -> bool {
    data_dir.join(HOST_FILE_NAME).symlink_metadata().is_ok()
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

/// `validateSocket`: the socket's directory (`lstat`, so a symlinked one is refused) is private and
/// ours, and the socket itself (`lstat`, so a symlink is refused) is a socket owned by us with no group or
/// other bits.
fn validate_socket(path: &Path) -> Result<(), LinkError> {
    if !path.is_absolute() {
        return Err(LinkError::Untrusted(UntrustedReason::NotPrivateSocket));
    }
    let dir = path.parent().ok_or(LinkError::Untrusted(UntrustedReason::NotPrivateSocket))?;
    let dir_stat = lstat(dir).map_err(|err| {
        if err == Errno::NOENT {
            LinkError::NotRunning
        } else {
            LinkError::Discovery("cannot stat the socket directory")
        }
    })?;
    if file_type(&dir_stat) == FileType::Symlink {
        return Err(LinkError::Untrusted(UntrustedReason::Symlink));
    }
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::os::unix::net::UnixListener;
    use std::process::Command;

    use super::*;

    fn private_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn write_host_file(dir: &Path, bytes: &[u8], mode: u32) {
        let path = dir.join(HOST_FILE_NAME);
        fs::write(&path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn untrusted(result: Result<Vec<u8>, LinkError>) -> Option<UntrustedReason> {
        match result {
            Err(LinkError::Untrusted(reason)) => Some(reason),
            _ => None,
        }
    }

    #[test]
    fn a_host_file_left_behind_is_told_from_one_that_was_taken_away() {
        let dir = private_dir();
        assert!(!host_file_left(dir.path()), "never written, or removed by a clean stop");
        write_host_file(dir.path(), b"{}", 0o600);
        assert!(host_file_left(dir.path()), "a killed host leaves it");
    }

    #[test]
    fn a_private_directory_and_file_are_read() {
        let dir = private_dir();
        write_host_file(dir.path(), b"{}", 0o600);
        assert_eq!(read_trusted_host_file(dir.path()).unwrap(), b"{}");
    }

    #[test]
    fn a_directory_open_to_others_is_refused() {
        let dir = private_dir();
        write_host_file(dir.path(), b"{}", 0o600);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(untrusted(read_trusted_host_file(dir.path())), Some(UntrustedReason::NotPrivateDirectory));
    }

    #[test]
    fn a_symlinked_host_file_is_refused() {
        let dir = private_dir();
        let target = dir.path().join("elsewhere.json");
        fs::write(&target, b"{}").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&target, dir.path().join(HOST_FILE_NAME)).unwrap();
        assert_eq!(untrusted(read_trusted_host_file(dir.path())), Some(UntrustedReason::Symlink));
    }

    #[test]
    fn a_host_file_open_to_the_group_is_refused() {
        let dir = private_dir();
        write_host_file(dir.path(), b"{}", 0o640);
        assert_eq!(untrusted(read_trusted_host_file(dir.path())), Some(UntrustedReason::NotPrivateFile));
    }

    #[test]
    fn a_fifo_in_place_of_the_host_file_is_refused() {
        let dir = private_dir();
        let status = Command::new("mkfifo").args(["-m", "600"]).arg(dir.path().join(HOST_FILE_NAME)).status().unwrap();
        assert!(status.success());
        assert_eq!(untrusted(read_trusted_host_file(dir.path())), Some(UntrustedReason::NotPrivateFile));
    }

    #[test]
    fn the_size_cap_is_exact() {
        let dir = private_dir();
        write_host_file(dir.path(), &vec![b' '; MAX_HOST_FILE_BYTES as usize], 0o600);
        assert!(read_trusted_host_file(dir.path()).is_ok());
        write_host_file(dir.path(), &vec![b' '; MAX_HOST_FILE_BYTES as usize + 1], 0o600);
        assert_eq!(untrusted(read_trusted_host_file(dir.path())), Some(UntrustedReason::TooLarge));
    }

    #[tokio::test]
    async fn a_relative_socket_path_is_refused_before_any_dial() {
        let result = dial_trusted(Path::new("relative/host.sock")).await;
        assert!(matches!(result, Err(LinkError::Untrusted(UntrustedReason::NotPrivateSocket))));
    }

    #[tokio::test]
    async fn a_socket_behind_a_symlinked_directory_is_refused() {
        let dir = private_dir();
        let _listener = UnixListener::bind(dir.path().join("host.sock")).unwrap();
        fs::set_permissions(dir.path().join("host.sock"), fs::Permissions::from_mode(0o600)).unwrap();
        let other = private_dir();
        let alias = other.path().join("alias");
        symlink(dir.path(), &alias).unwrap();
        let result = dial_trusted(&alias.join("host.sock")).await;
        assert!(matches!(result, Err(LinkError::Untrusted(UntrustedReason::Symlink))));
    }

    #[tokio::test]
    async fn a_socket_is_dialled_only_from_a_private_directory() {
        let dir = private_dir();
        let path = dir.path().join("host.sock");
        let _listener = UnixListener::bind(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(dial_trusted(&path).await.is_ok());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let result = dial_trusted(&path).await;
        assert!(matches!(result, Err(LinkError::Untrusted(UntrustedReason::NotPrivateDirectory))));
    }
}
