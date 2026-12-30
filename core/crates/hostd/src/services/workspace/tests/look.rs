//! The task's steps over real directories: what is watched, what is read again and when.

use std::os::unix::fs::PermissionsExt;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::time::Duration;

use fugue_proto::generated::fugue::workspace::v1 as pb;

use super::super::tests::{hash, next, Fixture, BOUND};
use super::super::watch::tests::{files, look};
use super::super::WORKSPACE_FILES;
use super::*;
use crate::events::Subscription;

/// Steps until it is published that `path` holds `content`: a look may also find a write half
/// made.
async fn heard(fx: &Fixture, looker: &mut Looker, events: &mut Subscription, path: &str, content: &str) {
    let version = hash(content.as_bytes());
    let published = async {
        loop {
            let mut event = Box::pin(next(events));
            if let std::task::Poll::Ready((_, change)) = futures::poll!(&mut event) {
                if change["path"] == path && change["version"] == version.as_str() {
                    return;
                }
                continue;
            }
            drop(event);
            fx.host.watch.signal.wake.notified().await;
            looker.step(&fx.host, false);
        }
    };
    tokio::time::timeout(Duration::from_secs(10), published).await.unwrap();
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
    // The look's thread stops before it watches the directory.
    let mut stuck = fx.hang.arm(&workspace.id, 1);
    looker.step(&fx.host, false);
    stuck.reached().await;

    // The same size and time, as a copy that keeps them leaves: only the content tells.
    let path = fx.repo().join("a");
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, "2").unwrap();
    fs::File::options().write(true).open(&path).unwrap().set_modified(modified).unwrap();
    drop(stuck);
    heard(&fx, &mut looker, &mut events, "a", "2").await;
}

/// Two workspaces with the files `a` and `b` open.
async fn two_open(fx: &Fixture, caller: super::super::Caller, one: &pb::Workspace) -> (pb::Workspace, pb::SetOpenFilesRequest) {
    let other = fx.dir.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("b"), "1").unwrap();
    let second = fx.create(caller).await;
    let two = fx.add_root(caller, &second, "repo", other).await.unwrap();
    let mut set = files(one, "w1", &["a"]);
    set.files.extend(files(&two, "w1", &["b"]).files);
    assert_eq!(Arc::clone(&fx.host).set_open_files(caller, set.clone()).await.unwrap().watched, 2);
    (two, set)
}

#[tokio::test]
async fn a_watch_that_hangs_holds_up_no_other_workspace() {
    let (fx, caller, one, mut events) = stopped("watch-hang").await;
    two_open(&fx, caller, &one).await;
    let mut looker = Looker::default();
    // The first workspace's thread stops as it watches its directory.
    let mut stuck = fx.hang.arm(&one.id, 1);
    looker.step(&fx.host, false);
    stuck.reached().await;

    let other = fx.dir.join("other");
    fs::write(other.join("b"), "22").unwrap();
    heard(&fx, &mut looker, &mut events, "b", "22").await;
    // Until only the thread that is stuck runs: what another one holds cannot be asked.
    while looker.looking() > 1 {
        tokio::time::timeout(BOUND, fx.host.watch.signal.wake.notified()).await.unwrap();
        looker.step(&fx.host, false);
    }
    // Watched, and heard again from a watcher of its own.
    assert_eq!(looker.watched().into_iter().collect::<Vec<_>>(), std::slice::from_ref(&other));
    assert_eq!(looker.watchers(), 1);
    fs::write(other.join("b"), "333").unwrap();
    heard(&fx, &mut looker, &mut events, "b", "333").await;

    drop(stuck);
    look(&fx, &mut looker, true).await;
    assert_eq!(looker.watchers(), 2);
}

#[tokio::test]
async fn a_watch_that_is_no_longer_wanted_is_removed() {
    let (fx, caller, workspace, _) = stopped("unwatch").await;
    let sub = fx.repo().join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("c"), "1").unwrap();
    let open = |paths: &[&str]| Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", paths));
    let mut looker = Looker::default();
    open(&["a", "sub/c"]).await.unwrap();
    look(&fx, &mut looker, false).await;
    assert_eq!(looker.watched(), HashSet::from([fx.repo(), sub.clone()]));

    // Closing a file leaves nothing to read, only a watch to remove.
    open(&["a"]).await.unwrap();
    look(&fx, &mut looker, false).await;
    assert_eq!(looker.watched(), HashSet::from([fx.repo()]));

    // One closed while its directory is being watched.
    open(&[]).await.unwrap();
    look(&fx, &mut looker, false).await;
    open(&["a", "sub/c"]).await.unwrap();
    let mut stuck = fx.hang.arm(&workspace.id, 1);
    looker.step(&fx.host, false);
    stuck.reached().await;
    open(&["a"]).await.unwrap();
    looker.step(&fx.host, false);
    drop(stuck);
    look(&fx, &mut looker, false).await;
    assert_eq!(looker.watched(), HashSet::from([fx.repo()]));

    // The whole workspace closed meanwhile: what the thread made goes with it.
    open(&[]).await.unwrap();
    look(&fx, &mut looker, false).await;
    open(&["a"]).await.unwrap();
    let mut stuck = fx.hang.arm(&workspace.id, 1);
    looker.step(&fx.host, false);
    stuck.reached().await;
    open(&[]).await.unwrap();
    assert!(!looker.step(&fx.host, false));
    drop(stuck);
    look(&fx, &mut looker, false).await;
    assert_eq!((looker.watched().len(), looker.watchers()), (0, 0));
}

#[tokio::test]
async fn watchers_made_again_while_a_thread_watches_are_heard() {
    let (fx, caller, workspace, mut events) = stopped("rebuild").await;
    Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])).await.unwrap();
    let mut looker = Looker::default();
    let mut stuck = fx.hang.arm(&workspace.id, 1);
    looker.step(&fx.host, false);
    stuck.reached().await;
    fx.host.watch.signal.lose();
    looker.step(&fx.host, false);
    drop(stuck);
    look(&fx, &mut looker, false).await;
    assert_eq!((looker.watched(), looker.watchers()), (HashSet::from([fx.repo()]), 1));
    fs::write(fx.repo().join("a"), "22").unwrap();
    heard(&fx, &mut looker, &mut events, "a", "22").await;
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
    heard(&fx, &mut looker, &mut events, "a", "22").await;
}

#[tokio::test]
async fn losses_close_together_are_made_up_once() {
    let (fx, caller, workspace, _) = stopped("storm").await;
    Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])).await.unwrap();
    let mut looker = Looker::default();
    look(&fx, &mut looker, false).await;

    // From here the clock moves only when the test moves it.
    tokio::time::pause();
    fx.host.watch.signal.lose();
    looker.step(&fx.host, false);
    tokio::time::advance(RESCAN_APART - Duration::from_millis(1)).await;
    fx.host.watch.signal.lose();
    looker.step(&fx.host, false);
    // The second waits.
    assert!(fx.host.watch.signal.take().lost);

    // Once an interval has passed it is made up.
    tokio::time::advance(Duration::from_millis(1)).await;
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
    heard(&fx, &mut looker, &mut events, "link/f", "22").await;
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
    heard(&fx, &mut looker, &mut events, "b", "22").await;

    drop(stuck);
    heard(&fx, &mut looker, &mut events, "a", "saved").await;
}

#[tokio::test]
async fn no_directory_is_watched_for_a_missing_file_where_nothing_is_read() {
    let (fx, caller, workspace, _) = stopped("kept-watch").await;
    let repo = fx.repo();
    // None of the directories is there yet.
    let request = files(&workspace, "w1", &["a", "kept/later", "gone/sub/later", "new/later"]);
    assert_eq!(Arc::clone(&fx.host).set_open_files(caller, request).await.unwrap().watched, 4);
    // One that the host keeps unread, and one behind a link that leaves the root.
    fs::create_dir(repo.join("kept")).unwrap();
    fs::create_dir_all(fx.dir.join("outside/sub")).unwrap();
    symlink(fx.dir.join("outside"), repo.join("gone")).unwrap();
    fs::create_dir(repo.join("new")).unwrap();
    let mut looker = Looker::default();
    look(&fx, &mut looker, false).await;
    assert_eq!(looker.watched(), HashSet::from([repo.clone(), repo.join("new")]));
}

#[tokio::test]
async fn a_local_file_is_not_sent_twice_and_its_links_are_judged_at_a_click() {
    let (fx, caller, workspace, _) = stopped("localfile").await;
    fs::write(fx.repo().join("a.md"), "[b](b.md)").unwrap();
    fs::write(fx.repo().join("LICENSE"), "x").unwrap();
    let ask = |known_stamp: &str, link: &str| pb::ReadLocalFileRequest {
        workspace_id: workspace.id.clone(),
        path: "a.md".to_owned(),
        known_stamp: known_stamp.to_owned(),
        link: link.to_owned(),
        ..Default::default()
    };
    let read = |request| Arc::clone(&fx.host).read_local_file(caller, request);
    let first = read(ask("", "")).await.unwrap();
    assert_eq!((first.kind.as_str(), first.open_action.as_str(), first.link.is_set()), ("text", "open", false));
    // The root that holds the file is named, so the client can watch it and tell its tabs apart.
    assert_eq!((first.root_name.is_empty(), first.root_relative_path.as_str()), (false, "a.md"));
    let again = read(ask(&first.stamp, "")).await.unwrap();
    assert_eq!((again.kind.as_str(), again.content.len()), ("unchanged", 0));

    // A file the host may not read is an answer of its own, not the error of a path that may not be named.
    fs::write(fx.repo().join("locked"), "x").unwrap();
    fs::set_permissions(fx.repo().join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    let locked = read(pb::ReadLocalFileRequest { path: "locked".to_owned(), ..ask("", "") }).await.unwrap();
    assert_eq!((locked.kind.as_str(), locked.content.as_str()), ("no_permission", ""));

    let root = fx.repo().canonicalize().unwrap();
    let found = read(ask("", "LICENSE#L1")).await.unwrap();
    let link = found.link.as_option().unwrap();
    assert_eq!((found.kind.as_str(), found.content.len(), link.kind.as_str(), link.line), ("link", 0, "file", 1));
    assert_eq!(link.path, root.join("LICENSE").to_str().unwrap());
    let verdict = |link: &str| {
        let asked = read(ask("", link));
        async move {
            let found = asked.await.unwrap();
            let link = found.link.as_option().unwrap();
            (link.kind.clone(), link.refusal.clone())
        }
    };
    let refused = |why: &str| ("refused".to_owned(), why.to_owned());
    assert_eq!(verdict("b.md").await, refused("The file does not exist."));
    // Out of the root and up to the top: judged as the absolute path it names.
    let up = format!("{}no/such", "../".repeat(64));
    assert_eq!(verdict(&up).await, refused("The file does not exist."));
    assert_eq!(verdict("/a/../b").await, refused("This link cannot be opened."));
}
