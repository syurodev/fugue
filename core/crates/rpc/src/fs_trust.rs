//! Private directory and Unix socket trust checks using only the Rust standard library.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{ErrorCode, RpcError, RpcResult};
use crate::server_config::{SOCKET_DIR_MODE, SOCKET_FILE_MODE};

static EUID_PROBE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Returns the effective user ID of the current process without `unsafe` or external crates.
pub fn current_euid() -> RpcResult<u32> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(status) = fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("Uid:") {
                    if let Some(euid) = rest.split_whitespace().nth(1).and_then(|s| s.parse::<u32>().ok()) {
                        return Ok(euid);
                    }
                }
            }
        }
    }
    euid_via_temp_file()
}

fn euid_via_temp_file() -> RpcResult<u32> {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = EUID_PROBE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let probe = dir.join(format!(".fugue-euid-probe-{pid}-{nanos}-{seq}"));
        match OpenOptions::new().write(true).create_new(true).mode(SOCKET_FILE_MODE).open(&probe) {
            Ok(file) => {
                let uid_res = file.metadata().map(|m| m.uid());
                drop(file);
                let _ = fs::remove_file(&probe);
                return uid_res.map_err(|_| RpcError::new(ErrorCode::Internal, "failed to stat euid probe file"));
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(RpcError::new(ErrorCode::Internal, "failed to create euid probe file")),
        }
    }
    Err(RpcError::new(ErrorCode::Internal, "failed to allocate euid probe file"))
}

/// Verifies that `path` is a real directory (not a symlink) owned by `expected_uid` with exact mode `0700`.
///
/// When `create_if_missing` is true and `path` does not exist, it is created with mode `0700` first.
/// Pre-existing directories with broader permissions (such as `0755`) are rejected without chmodding.
pub fn verify_private_dir(path: &Path, expected_uid: u32, create_if_missing: bool) -> RpcResult<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => check_private_dir_meta(path, &meta, expected_uid),
        Err(err) if err.kind() == io::ErrorKind::NotFound && create_if_missing => {
            match DirBuilder::new().recursive(true).mode(SOCKET_DIR_MODE).create(path) {
                Ok(()) => {}
                Err(create_err) if create_err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(RpcError::new(ErrorCode::Internal, "failed to create private socket directory")),
            }
            let meta = fs::symlink_metadata(path)
                .map_err(|_| RpcError::new(ErrorCode::PermissionDenied, "failed to inspect created socket directory"))?;
            check_private_dir_meta(path, &meta, expected_uid)
        }
        Err(_) => Err(RpcError::new(ErrorCode::PermissionDenied, "socket directory does not exist or is not accessible")),
    }
}

fn check_private_dir_meta(path: &Path, meta: &fs::Metadata, expected_uid: u32) -> RpcResult<()> {
    let ft = meta.file_type();
    if ft.is_symlink() {
        return Err(RpcError::new(ErrorCode::PermissionDenied, "socket directory must not be a symlink"));
    }
    if !ft.is_dir() {
        return Err(RpcError::new(ErrorCode::PermissionDenied, "socket directory path is not a directory"));
    }
    if meta.uid() != expected_uid {
        return Err(RpcError::new(ErrorCode::PermissionDenied, "socket directory is not owned by the current user"));
    }
    // The permission bits only, as the Go host compares: a directory under a setgid parent
    // inherits that bit.
    let perm = meta.mode() & 0o777;
    if perm != SOCKET_DIR_MODE {
        return Err(RpcError::new(
            ErrorCode::PermissionDenied,
            format!("socket directory {} must have mode {SOCKET_DIR_MODE:o}, got {perm:o}", path.display()),
        ));
    }
    Ok(())
}

/// Removes a leftover stale Unix socket only after verifying nothing is listening on it.
///
/// Callers must already hold the single-instance data directory lock (`fugue.lock`).
/// Non-socket files and sockets that accept a connection fail closed.
pub fn clear_stale_socket(path: &Path) -> RpcResult<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(RpcError::new(ErrorCode::Internal, "failed to inspect existing socket path")),
    };
    let ft = meta.file_type();
    if ft.is_symlink() || !ft.is_socket() {
        return Err(RpcError::new(ErrorCode::FailedPrecondition, "socket path already exists and is not a socket"));
    }
    if StdUnixStream::connect(path).is_ok() {
        return Err(RpcError::new(ErrorCode::FailedPrecondition, "socket path is already served by a live process"));
    }
    remove_file_if_exists(path)
}

/// Restricts the Unix socket file permissions to `mode` (`0600`) and verifies the resulting mode.
pub fn set_socket_mode(path: &Path, mode: u32) -> RpcResult<()> {
    let perms = fs::Permissions::from_mode(mode);
    fs::set_permissions(path, perms).map_err(|_| RpcError::new(ErrorCode::Internal, "failed to set socket file permissions"))?;
    let meta = fs::symlink_metadata(path).map_err(|_| RpcError::new(ErrorCode::Internal, "failed to verify socket file permissions"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_socket() || (meta.mode() & 0o7777) != mode {
        return Err(RpcError::new(ErrorCode::PermissionDenied, "socket file failed post-bind trust verification"));
    }
    Ok(())
}

/// Removes `path` if it exists; an absent file is not an error.
pub fn remove_file_if_exists(path: &Path) -> RpcResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(RpcError::new(ErrorCode::Internal, "failed to remove socket file")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let seq = EUID_PROBE_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("fugue-rpc-{label}-{}-{seq}", std::process::id()))
    }

    #[test]
    fn current_euid_succeeds_and_matches_created_dir() {
        let uid = current_euid().unwrap();
        let dir = unique_temp_dir("euid");
        verify_private_dir(&dir, uid, true).unwrap();
        let meta = fs::symlink_metadata(&dir).unwrap();
        assert_eq!(meta.uid(), uid);
        assert_eq!(meta.mode() & 0o777, 0o700);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_private_dir_refuses_broad_mode_and_wrong_uid() {
        let uid = current_euid().unwrap();
        let dir = unique_temp_dir("broad");
        DirBuilder::new().recursive(true).mode(0o755).create(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();

        let err = verify_private_dir(&dir, uid, true).unwrap_err();
        assert_eq!(err.code(), ErrorCode::PermissionDenied);

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let wrong_uid = verify_private_dir(&dir, uid.wrapping_add(1), false).unwrap_err();
        assert_eq!(wrong_uid.code(), ErrorCode::PermissionDenied);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_directory_that_inherits_the_setgid_bit_is_private() {
        let uid = current_euid().unwrap();
        let parent = unique_temp_dir("setgid");
        DirBuilder::new().mode(0o700).create(&parent).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o2700)).unwrap();

        let dir = parent.join("child");
        verify_private_dir(&dir, uid, true).unwrap();
        verify_private_dir(&dir, uid, false).unwrap();
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);

        let _ = fs::remove_dir_all(&parent);
    }

    #[test]
    fn verify_private_dir_refuses_symlink() {
        let uid = current_euid().unwrap();
        let real = unique_temp_dir("real");
        let link = unique_temp_dir("link");
        verify_private_dir(&real, uid, true).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let err = verify_private_dir(&link, uid, false).unwrap_err();
        assert_eq!(err.code(), ErrorCode::PermissionDenied);

        let _ = fs::remove_file(&link);
        let _ = fs::remove_dir_all(&real);
    }

    #[test]
    fn clear_stale_socket_refuses_regular_file() {
        let dir = unique_temp_dir("not-sock");
        let uid = current_euid().unwrap();
        verify_private_dir(&dir, uid, true).unwrap();
        let file = dir.join("fugue.sock");
        fs::write(&file, b"not a socket").unwrap();

        let err = clear_stale_socket(&file).unwrap_err();
        assert_eq!(err.code(), ErrorCode::FailedPrecondition);
        assert!(file.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
