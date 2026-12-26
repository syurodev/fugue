//! The open files and the saves, over real directories.

use std::fs;
use std::os::unix::fs::symlink;
use std::time::SystemTime;

use fugue_proto::generated::fugue::workspace::v1 as pb;

use super::super::look::Looker;
use super::super::tests::{hash, next, Fixture, BOUND};
use super::super::WORKSPACE_FILES;
use super::*;
use crate::events::Subscription;

pub(crate) fn files(workspace: &pb::Workspace, window: &str, paths: &[&str]) -> pb::SetOpenFilesRequest {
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

/// Drives the looks by hand, as the task does, once the task is stopped: until none runs.
pub(crate) async fn look(fx: &Fixture, looker: &mut Looker, everything: bool) {
    looker.step(&fx.host, everything);
    while looker.looking() > 0 {
        tokio::time::timeout(BOUND, fx.host.watch.signal.wake.notified()).await.unwrap();
        looker.step(&fx.host, false);
    }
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
    fx.host.stop_looking().await;
    let mut events = fx.subscribe(WORKSPACE_FILES).await;
    Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])).await.unwrap();

    // Watched, and then deaf: the write below is not reported.
    let mut looker = Looker::default();
    look(&fx, &mut looker, false).await;
    looker.deafen();

    // Same size and time: a look at those two sees nothing.
    fs::write(&file, "new").unwrap();
    restamp();
    look(&fx, &mut looker, true).await;
    assert!(quiet(&mut events).await);

    fx.host.watch.signal.lose();
    look(&fx, &mut looker, false).await;
    assert_eq!(next(&mut events).await.1["version"], hash(b"new"));
}

#[tokio::test]
async fn a_closed_connection_and_a_removed_root_stop_being_watched() {
    let fx = Fixture::new("drop");
    let (first, second) = (fx.connect(1), fx.connect(2));
    let workspace = fx.with_repo(first).await;
    fs::write(fx.repo().join("a"), "1").unwrap();
    fx.host.stop_looking().await;
    let open = |caller| Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"]));
    let mut looker = Looker::default();

    open(first).await.unwrap();
    fx.close(first);
    // At once: nothing waits for a look, so nothing piles up while none runs.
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
    look(&fx, &mut looker, true).await;
    assert!(!watching(&fx));
}

#[tokio::test]
async fn a_root_removed_while_a_set_is_read_is_not_watched() {
    let fx = Fixture::new("stale");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::write(fx.repo().join("a"), "1").unwrap();
    fx.host.stop_looking().await;
    // The set's thread stops with its workspace read and its files not.
    let mut stuck = fx.hang.arm(&workspace.id, 1);
    let set = tokio::spawn(Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])));
    stuck.reached().await;
    let request = pb::RemoveRootRequest {
        id: workspace.id.clone(),
        name: "repo".to_owned(),
        expected_hash: workspace.config_hash.clone(),
        ..Default::default()
    };
    Arc::clone(&fx.host).remove_root(caller, request).await.unwrap();

    drop(stuck);
    // Read, and dropped when the roots were settled: it is not counted.
    assert_eq!(set.await.unwrap().unwrap().watched, 0);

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
async fn a_save_marks_its_file_at_once() {
    let fx = Fixture::new("save-mark");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::write(fx.repo().join("a"), "0").unwrap();
    fx.host.stop_looking().await;
    Arc::clone(&fx.host).set_open_files(caller, files(&workspace, "w1", &["a"])).await.unwrap();
    let mut looker = Looker::default();
    look(&fx, &mut looker, false).await;
    assert!(lock(&fx.host.watch.open).due(|_| true).is_empty());
    Arc::clone(&fx.host).write_file(caller, save(&workspace, "c1", &hash(b"0"), "1")).await.unwrap();
    // No step has run: nothing is queued for one.
    assert_eq!(lock(&fx.host.watch.open).due(|_| true).len(), 1);
}

#[tokio::test]
async fn a_save_is_made_though_the_caller_went_away() {
    let fx = Fixture::new("save-gone");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    let file = fx.repo().join("a");
    fs::write(&file, "0").unwrap();
    let request = save(&workspace, "c1", &hash(b"0"), "1");
    // The save's thread stops while it loads the workspace, before it writes.
    let mut stuck = fx.hang.arm(&workspace.id, 0);
    let call = tokio::spawn(Arc::clone(&fx.host).write_file(caller, request.clone()));
    stuck.reached().await;
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    drop(stuck);

    // Runs once the save's thread gave the workspace back.
    fx.host.on_workspace(workspace.id.clone(), |_, _, _| ()).await.unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "1");
    fs::write(&file, "by hand").unwrap();
    let again = Arc::clone(&fx.host).write_file(caller, request).await.unwrap();
    assert_eq!(again.version, hash(b"1"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "by hand");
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

#[tokio::test]
async fn the_host_stops_with_files_watched() {
    let fx = Fixture::new("stop");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::write(fx.repo().join("a"), "1").unwrap();
    let request = pb::SetOpenFilesRequest {
        window_id: "w1".to_owned(),
        files: vec![pb::OpenFile {
            workspace_id: workspace.id.clone(),
            root_name: "repo".to_owned(),
            path: "a".to_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(Arc::clone(&fx.host).set_open_files(caller, request).await.unwrap().watched, 1);

    fx.host.close(BOUND).await.unwrap();
    assert_eq!(fx.host.supervisor.running(), 0);
    fx.store.close(BOUND).await.unwrap();
}

#[tokio::test]
async fn what_the_host_keeps_unread_is_not_read_through_a_root_that_holds_it() {
    let fx = Fixture::new("kept-dir");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::create_dir(fx.repo().join("kept")).unwrap();
    fs::write(fx.repo().join("kept/token"), "hunter2").unwrap();
    let request = pb::ReadWorkspaceFileRequest {
        workspace_id: workspace.id.clone(),
        root_name: "repo".to_owned(),
        path: "kept/token".to_owned(),
        ..Default::default()
    };
    let refused = Arc::clone(&fx.host).read_file(caller, request).await.unwrap_err();
    assert_eq!(refused.message(), "workspace path is not allowed");
}
