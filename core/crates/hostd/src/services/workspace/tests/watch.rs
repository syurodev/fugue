//! The open files and the saves, over real directories.

use std::fs;
use std::os::unix::fs::symlink;
use std::time::SystemTime;

use fugue_proto::generated::fugue::workspace::v1 as pb;
use notify::event::{AccessKind, AccessMode, Flag};

use super::super::tests::{hash, next, Fixture, BOUND};
use super::*;
use crate::events::Subscription;

fn files(workspace: &pb::Workspace, window: &str, paths: &[&str]) -> pb::SetOpenFilesRequest {
    let files = paths
        .iter()
        .map(|path| pb::OpenFile {
            workspace_id: workspace.id.clone(),
            root_name: "repo".to_owned(),
            path: (*path).to_owned(),
            ..Default::default()
        })
        .collect();
    pb::SetOpenFilesRequest { window_id: window.to_owned(), files, ..Default::default() }
}

fn watching(fx: &Fixture) -> bool {
    !lock(&fx.host.watch.open).is_empty()
}

/// Drives one look by hand, as the task does, once the task is stopped.
fn look(fx: &Fixture, looking: &mut Looking, everything: bool) {
    fx.host.look(looking, everything);
}

async fn quiet(events: &mut Subscription) -> bool {
    let mut next = Box::pin(events.next());
    futures::poll!(&mut next).is_pending()
}

#[test]
fn a_path_is_cleaned_as_go_cleans_it() {
    for (path, cleaned) in
        [("", "."), ("./a", "a"), ("a//b/", "a/b"), ("a/../b", "b"), ("../a", "../a"), ("a/../..", ".."), ("/../a", "/a")]
    {
        assert_eq!(clean(path), cleaned, "{path}");
    }
}

#[test]
fn reading_wakes_nothing_and_lost_notifications_are_remembered() {
    let signal = Signal::default();
    let access = |kind| notify::Event::new(EventKind::Access(kind)).add_path("/a".into());
    // Looking at a file opens it: heeding that would look for ever.
    signal.record(Ok(access(AccessKind::Open(AccessMode::Any))));
    assert!(lock(&signal.pending).paths.is_empty());
    signal.record(Ok(access(AccessKind::Close(AccessMode::Write))));
    assert_eq!(lock(&signal.pending).paths.len(), 1);
    assert!(!lock(&signal.pending).lost);

    for failure in [Ok(notify::Event::new(EventKind::Other).set_flag(Flag::Rescan)), Err(notify::Error::generic("gone"))] {
        lock(&signal.pending).lost = false;
        signal.record(failure);
        assert!(lock(&signal.pending).lost);
    }

    *lock(&signal.pending) = Pending::default();
    for at in 0..=PENDING_MAX {
        signal.record(Ok(notify::Event::new(EventKind::Any).add_path(format!("/{at}").into())));
    }
    let pending = lock(&signal.pending);
    assert!(pending.lost && pending.paths.is_empty());
}

#[tokio::test]
async fn a_change_a_swapped_link_and_a_removed_root_are_reported() {
    let fx = Fixture::new("watch");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    let repo = fx.repo();
    let outside = fx.dir.join("outside");
    for dir in [repo.join("sub"), outside.clone()] {
        fs::create_dir(dir).unwrap();
    }
    fs::write(repo.join("a"), "1").unwrap();
    fs::write(repo.join("sub/b"), "2").unwrap();
    fs::write(outside.join("b"), "hunter2").unwrap();
    let mut events = fx.subscribe(WORKSPACE_FILES).await;
    let request = files(&workspace, "w1", &["a", "./sub//b"]);
    assert_eq!(Arc::clone(&fx.host).set_open_files(caller, request).await.unwrap().watched, 2);

    fs::write(repo.join("a"), "22").unwrap();
    let (kind, change) = next(&mut events).await;
    assert_eq!(kind, "file_changed");
    assert_eq!((&change["path"], &change["size"]), (&serde_json::json!("a"), &serde_json::json!(2)));
    assert_eq!(change["version"], hash(b"22"));

    // The directory becomes a link out of the root: the file is gone, not followed.
    fs::rename(repo.join("sub"), repo.join("old")).unwrap();
    symlink(&outside, repo.join("sub")).unwrap();
    let (_, change) = next(&mut events).await;
    assert_eq!(change, serde_json::json!({"workspace_id": workspace.id, "root_name": "repo", "path": "sub/b", "deleted": true}));

    fs::remove_dir_all(&repo).unwrap();
    let (_, change) = next(&mut events).await;
    assert_eq!((&change["path"], &change["deleted"]), (&serde_json::json!("a"), &serde_json::json!(true)));
}

#[tokio::test]
async fn a_lost_notification_is_made_up_by_reading_every_file() {
    let fx = Fixture::new("lost");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    let file = fx.repo().join("a");
    fs::write(&file, "old").unwrap();
    let stamp = SystemTime::now();
    let restamp = || fs::File::options().write(true).open(&file).unwrap().set_modified(stamp).unwrap();
    restamp();
    // By hand from here, so that only what this test reports is heard.
    fx.host.close(BOUND).await.unwrap();
    let mut events = fx.subscribe(WORKSPACE_FILES).await;
    Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])).await.unwrap();

    // Same size and time: a look at those two sees nothing.
    fs::write(&file, "new").unwrap();
    restamp();
    let mut looking = Looking::default();
    lock(&fx.host.watch.signal.pending).paths.clear();
    look(&fx, &mut looking, true);
    assert!(quiet(&mut events).await);

    fx.host.watch.signal.record(Ok(notify::Event::new(EventKind::Other).set_flag(Flag::Rescan)));
    look(&fx, &mut looking, false);
    assert_eq!(next(&mut events).await.1["version"], hash(b"new"));
}

#[tokio::test]
async fn a_closed_connection_and_a_removed_root_stop_being_watched() {
    let fx = Fixture::new("drop");
    let (first, second) = (fx.connect(1), fx.connect(2));
    let workspace = fx.with_repo(first).await;
    fs::write(fx.repo().join("a"), "1").unwrap();
    fx.host.close(BOUND).await.unwrap();
    let open = |caller| Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"]));
    let mut looking = Looking::default();

    open(first).await.unwrap();
    fx.close(first);
    look(&fx, &mut looking, true);
    assert!(!watching(&fx));
    // A set that lands after its connection closed is not kept.
    let _ = open(first).await;
    assert!(!watching(&fx));

    open(second).await.unwrap();
    let request = pb::RemoveRootRequest {
        id: workspace.id.clone(),
        name: "repo".to_owned(),
        expected_hash: workspace.config_hash.clone(),
        ..Default::default()
    };
    Arc::clone(&fx.host).remove_root(second, request).await.unwrap();
    look(&fx, &mut looking, true);
    assert!(!watching(&fx));
}

#[tokio::test]
async fn a_root_removed_while_a_set_is_read_is_not_watched() {
    let fx = Fixture::new("stale");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::write(fx.repo().join("a"), "1").unwrap();
    fx.host.close(BOUND).await.unwrap();
    // No blocking call runs until these are given back.
    let held = Arc::clone(&fx.host.busy).acquire_many_owned(8).await.unwrap();
    let mut set = Box::pin(Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])));
    assert!(futures::poll!(&mut set).is_pending());
    // The set has its workspaces once this job, queued after its own, is done.
    fx.store.call(|_| Ok(())).await.unwrap();
    assert!(futures::poll!(&mut set).is_pending());
    let request = pb::RemoveRootRequest {
        id: workspace.id.clone(),
        name: "repo".to_owned(),
        expected_hash: workspace.config_hash.clone(),
        ..Default::default()
    };
    Arc::clone(&fx.host).remove_root(caller, request).await.unwrap();

    drop(held);
    set.await.unwrap();

    assert!(!watching(&fx));
}

#[tokio::test]
async fn the_windows_with_open_files_are_bounded() {
    let fx = Fixture::new("windows");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    let open = |window: String| Arc::clone(&fx.host).set_open_files(caller, files(&workspace, &window, &["a"]));
    for at in 0..64 {
        open(at.to_string()).await.unwrap();
    }
    assert_eq!(open("one more".to_owned()).await.unwrap_err().message(), "too many files are open (at most 256)");
    open("0".to_owned()).await.unwrap();
}

fn save(workspace: &pb::Workspace, command: &str, base: &str, content: &str) -> pb::WriteWorkspaceFileRequest {
    pb::WriteWorkspaceFileRequest {
        command_id: command.to_owned(),
        workspace_id: workspace.id.clone(),
        root_name: "repo".to_owned(),
        path: "a".to_owned(),
        base_version: base.to_owned(),
        content: content.to_owned(),
        ..Default::default()
    }
}

#[tokio::test]
async fn of_two_saves_over_one_version_one_wins_and_a_retry_writes_nothing() {
    let fx = Fixture::new("save");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    let file = fx.repo().join("a");
    fs::write(&file, "0").unwrap();
    let base = hash(b"0");
    let write = |command, content| Arc::clone(&fx.host).write_file(caller, save(&workspace, command, &base, content));

    let (one, other) = tokio::join!(write("c1", "1"), write("c2", "2"));
    let (won, lost, command, content) = match (one, other) {
        (Ok(won), Err(lost)) => (won, lost, "c1", "1"),
        (Err(lost), Ok(won)) => (won, lost, "c2", "2"),
        _ => panic!("both saves won or both lost"),
    };
    assert_eq!(lost.message(), "the file changed on disk since it was read");
    assert_eq!(fs::read_to_string(&file).unwrap(), content);

    fs::write(&file, "later").unwrap();
    let again = write(command, content).await.unwrap();
    assert_eq!(again.version, won.version);
    assert_eq!(fs::read_to_string(&file).unwrap(), "later");
}

#[tokio::test]
async fn a_save_is_made_though_the_caller_went_away() {
    let fx = Fixture::new("save-gone");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::write(fx.repo().join("a"), "0").unwrap();
    let base = hash(b"0");
    let request = save(&workspace, "c1", &base, "1");
    let held = Arc::clone(&fx.host.writes).lock_owned().await;
    let mut call = Box::pin(Arc::clone(&fx.host).write_file(caller, request.clone()));
    assert!(futures::poll!(&mut call).is_pending());
    drop(held);
    // Now it has the turn and hands the save to a thread.
    assert!(futures::poll!(&mut call).is_pending());
    drop(call);

    // The next save waits for the first to end.
    let again = Arc::clone(&fx.host).write_file(caller, request).await.unwrap();
    assert_eq!(again.version, hash(b"1"));
    assert_eq!(fs::read_to_string(fx.repo().join("a")).unwrap(), "1");
}

#[tokio::test]
async fn a_root_that_became_a_link_or_is_gone_is_not_read_or_written() {
    let fx = Fixture::new("swapped-root");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    let other = fx.dir.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("a"), "hunter2").unwrap();
    let read = pb::ReadWorkspaceFileRequest {
        workspace_id: workspace.id.clone(),
        root_name: "repo".to_owned(),
        path: "a".to_owned(),
        ..Default::default()
    };
    let write = save(&workspace, "c1", &hash(b"hunter2"), "x");

    fs::remove_dir(fx.repo()).unwrap();
    symlink(&other, fx.repo()).unwrap();
    let refused = Arc::clone(&fx.host).read_file(caller, read.clone()).await.unwrap_err();
    assert_eq!(refused.message(), "workspace root is invalid");
    let refused = Arc::clone(&fx.host).write_file(caller, write).await.unwrap_err();
    assert_eq!(refused.message(), "workspace root is invalid");
    assert_eq!(fs::read_to_string(other.join("a")).unwrap(), "hunter2");

    fs::remove_file(fx.repo()).unwrap();
    let refused = Arc::clone(&fx.host).read_file(caller, read).await.unwrap_err();
    assert_eq!(refused.message(), "workspace root is missing");
}

#[tokio::test]
async fn no_file_call_leaves_a_root_through_a_link() {
    let fx = Fixture::new("escape");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::create_dir(fx.dir.join("outside")).unwrap();
    fs::write(fx.dir.join("outside/a"), "hunter2").unwrap();
    symlink(fx.dir.join("outside"), fx.repo().join("out")).unwrap();
    let read = pb::ReadWorkspaceFileRequest {
        workspace_id: workspace.id.clone(),
        root_name: "repo".to_owned(),
        path: "out/a".to_owned(),
        ..Default::default()
    };
    let refused = Arc::clone(&fx.host).read_file(caller, read).await.unwrap_err();
    assert_eq!(refused.message(), "the path is outside the workspace root");
    let mut write = save(&workspace, "c1", &hash(b"hunter2"), "x");
    write.path = "out/a".to_owned();
    let refused = Arc::clone(&fx.host).write_file(caller, write).await.unwrap_err();
    assert_eq!(refused.message(), "the path is outside the workspace root");
    assert_eq!(fs::read_to_string(fx.dir.join("outside/a")).unwrap(), "hunter2");
}
