//! Tests of the background marker and lock checks (FUG-398).

use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

use super::*;

fn dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    d
}

fn uid() -> u32 {
    my_uid()
}

fn dead(_: i64) -> bool {
    false
}
fn alive(_: i64) -> bool {
    true
}

#[test]
fn the_marker_is_off_until_it_is_set() {
    let d = dir();
    assert_eq!(is_background_enabled(d.path(), uid()), Ok(false));
    set_enabled(d.path(), true, uid()).unwrap();
    assert_eq!(is_background_enabled(d.path(), uid()), Ok(true));
    assert_eq!(fs::metadata(d.path().join(ENABLED_FILE)).unwrap().mode() & 0o777, 0o600);
    set_enabled(d.path(), true, uid()).unwrap();
    set_enabled(d.path(), false, uid()).unwrap();
    assert_eq!(is_background_enabled(d.path(), uid()), Ok(false));
    set_enabled(d.path(), false, uid()).unwrap();
}

#[test]
fn a_loose_or_linked_marker_is_refused() {
    let d = dir();
    let marker = d.path().join(ENABLED_FILE);
    fs::write(&marker, b"").unwrap();
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(is_background_enabled(d.path(), uid()).is_err());
    fs::remove_file(&marker).unwrap();
    symlink("/etc/hostname", &marker).unwrap();
    assert!(is_background_enabled(d.path(), uid()).is_err());
    assert!(set_enabled(d.path(), false, uid()).is_err(), "a link is not removed through");
    assert!(marker.symlink_metadata().is_ok());
}

#[test]
fn a_loose_data_dir_is_refused() {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(is_background_enabled(d.path(), uid()).is_err());
    assert!(matches!(acquire_with(d.path(), uid(), 1, &dead), Err(LockError::Untrusted(_))));
}

#[test]
fn the_lock_is_0600_and_names_the_pid() {
    let d = dir();
    let lock = acquire_with(d.path(), uid(), 4242, &dead).unwrap();
    let path = d.path().join(LOCK_FILE);
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"pid":4242}"#);
    drop(lock);
    assert!(!path.exists(), "released on drop");
}

#[test]
fn a_live_owner_keeps_the_lock() {
    let d = dir();
    let _first = acquire_with(d.path(), uid(), 100, &dead).unwrap();
    assert_eq!(acquire_with(d.path(), uid(), 200, &alive).err(), Some(LockError::Owned));
}

#[test]
fn a_dead_owner_is_replaced() {
    let d = dir();
    fs::write(d.path().join(LOCK_FILE), br#"{"pid":100}"#).unwrap();
    fs::set_permissions(d.path().join(LOCK_FILE), fs::Permissions::from_mode(0o600)).unwrap();
    let _mine = acquire_with(d.path(), uid(), 200, &dead).unwrap();
    assert_eq!(fs::read_to_string(d.path().join(LOCK_FILE)).unwrap(), r#"{"pid":200}"#);
}

#[test]
fn a_garbled_lock_is_stale() {
    for body in ["", "not json", r#"{"pid":"x"}"#, "{}"] {
        let d = dir();
        let path = d.path().join(LOCK_FILE);
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(acquire_with(d.path(), uid(), 7, &alive).is_ok(), "{body:?}");
    }
}

#[test]
fn a_loose_or_linked_lock_is_refused_not_replaced() {
    let d = dir();
    let path = d.path().join(LOCK_FILE);
    fs::write(&path, br#"{"pid":1}"#).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(matches!(acquire_with(d.path(), uid(), 7, &dead), Err(LockError::Untrusted(_))));
    fs::remove_file(&path).unwrap();
    symlink("/etc/hostname", &path).unwrap();
    assert!(matches!(acquire_with(d.path(), uid(), 7, &dead), Err(LockError::Untrusted(_))));
}

#[test]
fn another_uid_is_refused() {
    let d = dir();
    assert!(matches!(acquire_with(d.path(), uid() + 1, 7, &dead), Err(LockError::Untrusted(_))));
}

#[test]
fn drop_leaves_a_lock_that_names_someone_else() {
    let d = dir();
    let lock = acquire_with(d.path(), uid(), 1, &dead).unwrap();
    fs::write(d.path().join(LOCK_FILE), br#"{"pid":2}"#).unwrap();
    drop(lock);
    assert!(d.path().join(LOCK_FILE).exists());
}

#[test]
fn pid_liveness_sees_this_process_and_not_a_bogus_one() {
    assert!(pid_alive(i64::from(std::process::id())));
    assert!(!pid_alive(0));
    assert!(!pid_alive(-5));
    assert!(!pid_alive(i64::MAX));
}
