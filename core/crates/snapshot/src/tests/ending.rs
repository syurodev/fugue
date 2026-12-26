//! A host that is forced to end: its git commands end with it and take their lock files along.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
