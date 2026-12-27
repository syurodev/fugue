//! A host that is forced to end: its git commands end with it and take their lock files along.

use std::os::unix::process::ExitStatusExt;
use std::process::Stdio;
use std::time::Duration;

use rustix::process::Signal;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use super::{write, Engine, Fixture};
use crate::limits::Limits;
use crate::store::Store;

#[tokio::test(flavor = "multi_thread")]
async fn commands_under_way_end_without_their_lock_files_and_none_starts_after() {
    let fx = Fixture::new();
    let store = Store::new(fx.config(Limits::default()).await);
    let groups = store.groups.clone();
    let engine = Engine::new(store, &fx.tree).await;
    write(&fx.tree, "a", "1\n");
    let tree = engine.snap().await.tree;
    let lease = engine.repo.lock().await.unwrap();

    // A command that holds a lock file while it waits for more.
    let target = engine.repo.target(&lease);
    let mut held = engine.context.git.spawn(target, &[], "update-ref", &["--stdin"], true).unwrap();
    let mut stdin = held.stdin().unwrap();
    stdin.write_all(format!("start\ncreate refs/fugue/held {tree}\nprepare\n").as_bytes()).await.unwrap();
    let (mut stdout, mut said) = (held.stdout().unwrap(), Vec::new());
    while !said.ends_with(b"prepare: ok\n") {
        assert!(stdout.read_buf(&mut said).await.unwrap() > 0, "git ended: {}", String::from_utf8_lossy(&said));
    }
    let lock = engine.repo.git_dir.join("refs/fugue/held.lock");
    assert!(lock.is_file());

    groups.end();

    // Its input stays open, so only the end asked of it can end it.
    // A timeout here: the command goes on.
    tokio::time::timeout(Duration::from_secs(20), held.finish()).await.unwrap().unwrap_err();
    assert!(!lock.exists(), "git left its lock file");
    assert!(engine.context.git.spawn(target, &[], "version", &[], false).is_err(), "a command started after the end");
    drop(stdin);
}

/// A command that does not end when asked is killed. A git that ran on could remove the lock file
/// that the next host's git had taken in its place.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_does_not_end_when_asked_is_killed() {
    let fx = Fixture::new();
    let store = Store::new(fx.config(Limits::default()).await);
    // Stands for such a git: it ignores the signal that asks it to end.
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "trap '' TERM; echo ready; read line"]).process_group(0).kill_on_drop(true);
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let (mut child, _member) = store.groups.spawn(&mut command).unwrap();
    // Kept open, so that only a signal ends it.
    let stdin = child.stdin.take().unwrap();
    let mut said = [0; 6];
    child.stdout.take().unwrap().read_exact(&mut said).await.unwrap();

    store.groups.end_within(Duration::from_millis(100));

    // A timeout here: the command goes on.
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait()).await.unwrap().unwrap();
    assert_eq!(status.signal(), Some(Signal::KILL.as_raw()));
    drop(stdin);
}

/// Starts `script` as a command among the engine's and ends them; `reaped`, after its own process
/// was reaped. What it started keeps its output open for as long as it runs.
async fn ended_with_what_it_started(script: &str, reaped: bool) {
    let fx = Fixture::new();
    let store = Store::new(fx.config(Limits::default()).await);
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]).process_group(0).kill_on_drop(true).stdout(Stdio::piped());
    let (mut child, _member) = store.groups.spawn(&mut command).unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut said = [0; 6];
    stdout.read_exact(&mut said).await.unwrap();
    if reaped {
        child.wait().await.unwrap();
    }

    store.groups.end_within(Duration::from_millis(100));

    // A timeout here: what it started goes on.
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stdout.read_to_end(&mut rest)).await.unwrap().unwrap();
}

/// The command ends when asked, what it started does not: that is killed with its group.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_command_leaves_in_its_group_is_killed_when_it_ends() {
    ended_with_what_it_started("(trap '' TERM; echo ready; exec sleep 30) & wait", false).await;
}

/// The same once its owner reaped it, as the engine does as soon as a command ends.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_reaped_command_left_in_its_group_is_killed() {
    ended_with_what_it_started("(trap '' TERM; echo ready; exec sleep 30) &", true).await;
}
