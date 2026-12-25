//! The task's steps over real directories: what is watched, what is read again and when.

use std::fs;
use std::os::unix::fs::symlink;
use std::time::Duration;

use fugue_proto::generated::fugue::workspace::v1 as pb;

use super::super::tests::{hash, next, Fixture, BOUND};
use super::super::watch::tests::{files, look};
use super::super::WORKSPACE_FILES;
use super::*;
use crate::events::Subscription;

/// Steps until a change of `path` is published.
async fn change(fx: &Fixture, looker: &mut Looker, events: &mut Subscription, path: &str) -> serde_json::Value {
    let published = async {
        loop {
            let mut event = Box::pin(next(events));
            if let std::task::Poll::Ready((_, change)) = futures::poll!(&mut event) {
                if change["path"] == path {
                    return change;
                }
                continue;
            }
            drop(event);
            fx.host.watch.signal.wake.notified().await;
            looker.step(&fx.host, false);
        }
    };
    tokio::time::timeout(Duration::from_secs(10), published).await.unwrap()
}

/// A workspace whose root holds `a`, with the task stopped.
async fn stopped(name: &str) -> (Fixture, super::super::Caller, pb::Workspace, Subscription) {
    let fx = Fixture::new(name);
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::write(fx.repo().join("a"), "1").unwrap();
    fx.host.stop_looking().await;
    let events = fx.subscribe(WORKSPACE_FILES).await;
    (fx, caller, workspace, events)
}

#[tokio::test]
async fn a_file_is_read_again_once_its_directory_is_watched() {
    let (fx, caller, workspace, mut events) = stopped("reread").await;
    Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])).await.unwrap();
    let mut looker = Looker::default();
    looker.step(&fx.host, false);
    // The first look ends; its directory is not watched yet.
    while looker.found() == 0 {
        tokio::time::timeout(BOUND, fx.host.watch.signal.wake.notified()).await.unwrap();
    }
    assert!(looker.watched().is_empty());

    // The same size and time, as a copy that keeps them leaves: only the content tells.
    let path = fx.repo().join("a");
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, "2").unwrap();
    fs::File::options().write(true).open(&path).unwrap().set_modified(modified).unwrap();
    looker.step(&fx.host, false);
    assert_eq!(change(&fx, &mut looker, &mut events, "a").await["version"], hash(b"2"));
}

#[tokio::test]
async fn a_watcher_that_stopped_hearing_is_made_again_after_a_loss() {
    let (fx, caller, workspace, mut events) = stopped("deaf").await;
    Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])).await.unwrap();
    let mut looker = Looker::default();
    look(&fx, &mut looker, false).await;
    assert!(!looker.watched().is_empty());
    looker.deafen();

    fx.host.watch.signal.lose();
    look(&fx, &mut looker, false).await;
    // Only a notification can tell: nothing polls here.
    fs::write(fx.repo().join("a"), "22").unwrap();
    assert_eq!(change(&fx, &mut looker, &mut events, "a").await["version"], hash(b"22"));
}

#[tokio::test]
async fn losses_close_together_are_made_up_once() {
    let (fx, caller, workspace, _) = stopped("storm").await;
    Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])).await.unwrap();
    let mut looker = Looker::default();
    look(&fx, &mut looker, false).await;

    fx.host.watch.signal.lose();
    looker.step(&fx.host, false);
    // However long this test is held up, no interval has passed since that rescan.
    looker.rescanned = Some(Instant::now() + Duration::from_secs(3600));
    fx.host.watch.signal.lose();
    looker.step(&fx.host, false);
    // The second waits.
    assert!(fx.host.watch.signal.take().lost);

    // Once an interval has passed it is made up.
    looker.rescanned = Instant::now().checked_sub(RESCAN_APART);
    fx.host.watch.signal.lose();
    looker.step(&fx.host, false);
    assert!(!fx.host.watch.signal.take().lost);
}

#[tokio::test]
async fn a_file_behind_a_linked_directory_is_watched_where_it_is() {
    let (fx, caller, workspace, mut events) = stopped("linked").await;
    let real = fx.repo().join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("f"), "1").unwrap();
    symlink(&real, fx.repo().join("link")).unwrap();
    Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["link/f"])).await.unwrap();
    let mut looker = Looker::default();
    look(&fx, &mut looker, false).await;
    assert_eq!(looker.watched().into_iter().collect::<Vec<_>>(), std::slice::from_ref(&real));

    fs::write(real.join("f"), "22").unwrap();
    assert_eq!(change(&fx, &mut looker, &mut events, "link/f").await["version"], hash(b"22"));
}

#[tokio::test]
async fn a_look_that_hangs_holds_up_no_save_no_set_and_no_other_workspace() {
    let (fx, caller, one, mut events) = stopped("look-hang").await;
    let other = fx.dir.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("b"), "1").unwrap();
    let second = fx.create(caller).await;
    let two = fx.add_root(caller, &second, "repo", other.clone()).await.unwrap();
    let mut set = files(&one, "w1", &["a"]);
    set.files.extend(files(&two, "w1", &["b"]).files);
    assert_eq!(Arc::clone(&fx.host).set_open_files(caller, set.clone()).await.unwrap().watched, 2);
    let mut looker = Looker::default();
    let mut stuck = fx.hang.arm(&one.id, 0);
    looker.step(&fx.host, true);
    stuck.reached().await;

    let request = pb::WriteWorkspaceFileRequest {
        command_id: "c1".to_owned(),
        workspace_id: one.id.clone(),
        root_name: "repo".to_owned(),
        path: "a".to_owned(),
        base_version: hash(b"1"),
        content: "saved".to_owned(),
        ..Default::default()
    };
    tokio::time::timeout(BOUND, Arc::clone(&fx.host).write_file(caller, request)).await.unwrap().unwrap();
    tokio::time::timeout(BOUND, Arc::clone(&fx.host).set_open_files(caller, set)).await.unwrap().unwrap();
    fs::write(other.join("b"), "22").unwrap();
    assert_eq!(change(&fx, &mut looker, &mut events, "b").await["version"], hash(b"22"));

    drop(stuck);
    assert_eq!(change(&fx, &mut looker, &mut events, "a").await["version"], hash(b"saved"));
}
