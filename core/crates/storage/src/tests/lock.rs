use std::fs;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};
use std::path::Path;

use fugue_platform::errcode::{Code, Error};

use super::{mode, TempDir};
use crate::datadir::{is_network_filesystem_name, network_filesystem_magic, DataDir};
use crate::{DataDirLocked, DirLock, LOCK_FILE_NAME};

fn is_locked(err: &Error) -> bool {
    std::error::Error::source(err).is_some_and(|cause| cause.is::<DataDirLocked>())
}

#[test]
fn one_holder_at_a_time_whatever_path_reaches_the_directory() {
    let base = TempDir::new();
    let dir = base.join("real/Fugue");
    let first = DirLock::acquire(&dir).unwrap();
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join(LOCK_FILE_NAME)), 0o600);

    symlink(&dir, base.join("alias")).unwrap();
    for path in [dir.clone(), base.join("alias"), dir.join("../Fugue")] {
        let err = DirLock::acquire(&path).err().unwrap();
        assert_eq!(err.code(), Code::FailedPrecondition);
        assert!(is_locked(&err), "{err}");
    }
    drop(first);
    let again = DirLock::acquire(&base.join("alias")).unwrap();
    assert_eq!(again.data_dir(), dir.canonicalize().unwrap());
    assert!(dir.join(LOCK_FILE_NAME).exists());
}

#[test]
fn a_directory_open_to_others_is_refused_and_left_alone() {
    let base = TempDir::new();
    let dir = base.join("broad");
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();

    let err = DirLock::acquire(&dir).err().unwrap();
    assert_eq!(err.code(), Code::FailedPrecondition);
    assert_eq!(mode(&dir), 0o755);
    assert!(!dir.join(LOCK_FILE_NAME).exists());
}

#[test]
fn a_lock_file_that_is_not_a_regular_file_is_refused() {
    let base = TempDir::new();
    let target = base.join("target");
    fs::write(&target, b"keep").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&target, base.join(LOCK_FILE_NAME)).unwrap();
    assert_eq!(DirLock::acquire(base.path()).err().unwrap().code(), Code::FailedPrecondition);
    assert_eq!(mode(&target), 0o644);

    fs::remove_file(base.join(LOCK_FILE_NAME)).unwrap();
    fs::create_dir(base.join(LOCK_FILE_NAME)).unwrap();
    assert_eq!(DirLock::acquire(base.path()).err().unwrap().code(), Code::FailedPrecondition);
}

#[test]
fn a_blank_directory_is_refused() {
    for blank in ["", "  "] {
        assert_eq!(DirLock::acquire(Path::new(blank)).err().unwrap().code(), Code::InvalidArgument);
    }
}

fn on_network(_: &OwnedFd, _: &Path) -> Result<(), Error> {
    Err(Error::new(Code::FailedPrecondition, "network filesystem"))
}

#[test]
fn a_network_filesystem_is_refused_before_anything_is_written() {
    let base = TempDir::new();
    let err = DataDir::open_on(base.path(), on_network).err().unwrap();
    assert_eq!(err.code(), Code::FailedPrecondition);
    assert_eq!(fs::read_dir(base.path()).unwrap().count(), 0);
}

#[test]
fn the_network_filesystems_of_the_go_host_are_known() {
    let magics = [0x6969, 0x6e667364, 0x517b, 0xff534d42, 0xfe534d42, 0x5346414f, 0x00c36400, 0x47504653, 0x0bd00bd0, 0x73757245];
    for magic in magics.into_iter().chain([0x19830326]) {
        assert!(network_filesystem_magic(magic).is_some(), "{magic:#x}");
    }
    assert_eq!(network_filesystem_magic(0xef53), None);

    let names = ["nfs", "nfs4", "nfsd", "smb", " SMBFS ", "cifs", "smb2", "afp", "afpfs", "webdav", "ceph", "coda", "lustre"];
    for name in names.into_iter().chain(["gpfs", "fhgfs"]) {
        assert!(is_network_filesystem_name(name), "{name}");
    }
    assert!(!is_network_filesystem_name("ext4") && !is_network_filesystem_name("apfs"));
}

#[test]
fn a_directory_that_inherits_the_setgid_bit_is_private() {
    let base = TempDir::new();
    fs::set_permissions(base.path(), fs::Permissions::from_mode(0o2700)).unwrap();
    let dir = base.join("data");
    DirLock::acquire(&dir).unwrap();
    assert_eq!(mode(&dir) & 0o777, 0o700);
    DirLock::acquire(&dir).unwrap();
}
