#![allow(clippy::disallowed_methods)]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;

use tokio::time::sleep;

use super::*;

fn socket(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("fgb-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.join("s.sock");
    (dir, path)
}

#[tokio::test(start_paused = true)]
async fn a_socket_given_up_within_a_second_is_taken() {
    let (dir, path) = socket("retry");
    let other = UnixListener::bind(&path).unwrap();
    let at = path.clone();
    // As the Go host leaves: it closes, which removes the path, and removes the path again.
    let leaving = tokio::spawn(async move {
        sleep(BETWEEN * 4 + BETWEEN / 2).await;
        drop(other);
        let _ = fs::remove_file(&at);
        sleep(BETWEEN).await;
        fs::remove_file(&at).unwrap();
    });

    let bound = bind_socket(&path).await.unwrap();

    leaving.await.unwrap();
    UnixStream::connect(&path).unwrap();
    drop(bound);
    let _ = fs::remove_dir_all(&dir);
}

/// The Go host can be held up between closing its socket and removing the path once more. What
/// this host bound meanwhile is removed then, so it binds again once that process is gone.
#[tokio::test(start_paused = true)]
async fn a_socket_is_kept_only_once_the_process_that_held_it_is_gone() {
    let (dir, path) = socket("held-up");
    let other = UnixListener::bind(&path).unwrap();
    let left = Arc::new(AtomicBool::new(false));
    let (at, leaves) = (path.clone(), Arc::clone(&left));
    let leaving = tokio::spawn(async move {
        sleep(BETWEEN * 4 + BETWEEN / 2).await;
        drop(other);
        fs::remove_file(&at).unwrap();
        // Held up for longer than one try.
        sleep(BETWEEN * 5).await;
        fs::remove_file(&at).unwrap();
        leaves.store(true, Ordering::Release);
    });

    let asked = AtomicI32::new(0);
    let bound = bind_beside(&path, |pid| {
        asked.store(pid, Ordering::Release);
        !left.load(Ordering::Acquire)
    })
    .await
    .unwrap();

    leaving.await.unwrap();
    UnixStream::connect(&path).unwrap();
    assert_eq!(asked.load(Ordering::Acquire), i32::try_from(std::process::id()).unwrap(), "the holder of the socket");
    drop(bound);
    let _ = fs::remove_dir_all(&dir);
}

/// A Go host that had closed its socket can remove the path just after this host bound it at its
/// first try: the last look before the host announces itself binds it again.
#[tokio::test(start_paused = true)]
async fn a_socket_whose_path_was_removed_is_bound_again() {
    let (dir, path) = socket("removed");
    let made = |path: &PathBuf| fs::metadata(path).unwrap().ino();
    let kept = bind_socket(&path).await.unwrap();
    let first = made(&path);
    let kept = kept.reachable().await.unwrap();
    assert_eq!(made(&path), first, "one still at its path was bound anew");
    drop(kept);
    let bound = bind_socket(&path).await.unwrap();
    fs::remove_file(&path).unwrap();

    let server = bound.reachable().await.unwrap();

    UnixStream::connect(&path).unwrap();
    drop(server);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_process_that_is_gone_does_not_run() {
    assert!(running(i32::try_from(std::process::id()).unwrap()));
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    child.wait().unwrap();
    assert!(!running(pid));
}

#[tokio::test(start_paused = true)]
async fn a_socket_that_stays_taken_is_refused() {
    let (dir, path) = socket("taken");
    let _other = UnixListener::bind(&path).unwrap();

    let refused = bind_socket(&path).await.err().unwrap();

    assert!(refused.starts_with("bind socket: "), "{refused}");
    let _ = fs::remove_dir_all(&dir);
}
