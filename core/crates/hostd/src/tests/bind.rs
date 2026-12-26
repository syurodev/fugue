use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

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

#[tokio::test(start_paused = true)]
async fn a_socket_that_stays_taken_is_refused() {
    let (dir, path) = socket("taken");
    let _other = UnixListener::bind(&path).unwrap();

    let refused = bind_socket(&path).await.err().unwrap();

    assert!(refused.starts_with("bind socket: "), "{refused}");
    let _ = fs::remove_dir_all(&dir);
}
