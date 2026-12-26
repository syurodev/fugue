//! Whole turns: the snapshot before, the changes after, overlap, the baselines, and that nothing
//! of a turn is left once it ended or was given up.

use std::path::Path;
use std::time::Duration;

use fugue_transcript::{TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL, TURN_DIFF_UNAVAILABLE};

use super::{git, write, Fixture};
use crate::limits::Limits;
use crate::turns::{BaselineStatus, Root, TurnEnd};

fn refs(data: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for repo in std::fs::read_dir(data.join("snapshots")).into_iter().flatten().flatten() {
        let Ok(checkpoints) = std::fs::read_dir(repo.path().join("refs/fugue/cp")) else { continue };
        for checkpoint in checkpoints.flatten() {
            for slot in std::fs::read_dir(checkpoint.path()).unwrap().flatten() {
                found.push(format!("{}/{}", checkpoint.file_name().display(), slot.file_name().display()));
            }
        }
    }
    found
}

fn files(end: &TurnEnd) -> Vec<(String, String)> {
    end.content.iter().flat_map(|c| c.files.iter().map(|f| (f.path.clone(), f.change.clone()))).collect()
}

fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
}

/// An AWS key, built here so the source holds nothing that reads as one.
fn key() -> String {
    format!("AKIA{}QXJ7MNBVCXZQ", "Z".repeat(4))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_file_keeps_no_copy_of_an_earlier_turn() {
    let fx = Fixture::new();
    write(&fx.tree, "a.txt", "one\n");
    write(&fx.tree, "b.txt", "one\n");
    let (turns, _) = fx.turns().await;
    turns.warm(&fx.roots()).await.unwrap();
    for (turn, expected) in [("t1", BaselineStatus::Available), ("t2", BaselineStatus::None)] {
        let id = turns.begin("s", &fx.roots()).await.unwrap();
        turns.track("s", turn, &[&fx.tree]);
        match turn {
            "t1" => {
                write(&fx.tree, "a.txt", "two\n");
                write(&fx.tree, "b.txt", "two\n");
            }
            _ => std::fs::remove_file(fx.tree.join("a.txt")).unwrap(),
        }
        turns.end("s", turn, Some(&id)).await;
        assert_eq!(turns.baseline("s", &fx.tree.join("a.txt")).status, expected, "{turn}");
    }
    // Removed between turns: no turn saw it, and what the last one that changed it started with stays.
    std::fs::remove_file(fx.tree.join("b.txt")).unwrap();
    assert_eq!(turns.baseline("s", &fx.tree.join("b.txt")).status, BaselineStatus::Available);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_records_its_changes_and_leaves_nothing_behind() {
    let fx = Fixture::new();
    write(&fx.tree, "kept.txt", "one\ntwo\n");
    write(&fx.tree, "gone.txt", "bye\n");
    let (turns, _) = fx.turns().await;
    turns.warm(&fx.roots()).await.unwrap();
    assert!(refs(&fx.data).is_empty(), "warming keeps no ref");

    let id = turns.begin("s", &fx.roots()).await.unwrap();
    assert_eq!(refs(&fx.data), vec![format!("{id}/before")]);
    turns.track("s", "t1", &[&fx.tree]);
    write(&fx.tree, "kept.txt", "one\n2\n");
    write(&fx.tree, "new.env", format!("AWS_ACCESS_KEY_ID={}\n", key()));
    std::fs::remove_file(fx.tree.join("gone.txt")).unwrap();

    let end = turns.end("s", "t1", Some(&id)).await;
    assert_eq!(end.metadata.status, TURN_DIFF_COMPLETE);
    assert_eq!((end.metadata.files_added, end.metadata.files_modified, end.metadata.files_deleted), (1, 1, 1));
    assert_eq!((end.metadata.lines_added, end.metadata.lines_removed), (2, 2));
    assert!(!end.metadata.overlapped);
    assert_eq!(files(&end), pairs(&[("gone.txt", "delete"), ("kept.txt", "modify"), ("new.env", "add")]));

    let (metadata, content) = end.notice.unwrap();
    assert_eq!((metadata.findings, metadata.files, metadata.scan_incomplete), (1, 1, false));
    assert!(content.text.contains("new.env:1 AKIA"), "{}", content.text);
    assert!(!content.text.contains(&key()), "the value is masked");

    let view = turns.baseline("s", &fx.tree.join("kept.txt"));
    assert_eq!((view.status, view.content.as_str(), view.file_existed), (BaselineStatus::Available, "one\ntwo", true));
    let view = turns.baseline("s", &fx.tree.join("new.env"));
    assert_eq!((view.status, view.content.as_str(), view.file_existed), (BaselineStatus::Available, "", false));
    assert_eq!(turns.baseline("s", &fx.tree.join("gone.txt")).status, BaselineStatus::None);
    assert_eq!(turns.baseline("other", &fx.tree.join("kept.txt")).status, BaselineStatus::None);
    assert!(!format!("{view:?}").contains("one"), "no content in Debug");

    assert_eq!((turns.held(), turns.overlaps().open_count()), (0, 0));
    assert!(refs(&fx.data).is_empty());
    turns.release_session("s");
    assert_eq!(turns.baseline("s", &fx.tree.join("kept.txt")).status, BaselineStatus::None);
}

#[tokio::test(flavor = "multi_thread")]
async fn several_directories_give_labelled_paths_and_an_honest_partial() {
    let fx = Fixture::new();
    let (a, b) = (fx.temp.0.join("a"), fx.temp.0.join("b"));
    write(&a, "x", "1\n");
    write(&b, "x", "1\n");
    let roots = vec![Root { label: "api".into(), path: a.clone() }, Root { label: "web".into(), path: b.clone() }];
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &roots).await.unwrap();
    write(&a, "x", "2\n");
    write(&b, "y", "new\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(end.metadata.status, TURN_DIFF_COMPLETE);
    assert_eq!(files(&end), pairs(&[("api/x", "modify"), ("web/y", "add")]));
    assert_eq!(turns.baseline("s", &a.join("x")).content, "1", "the buffer form, without the last newline");

    // One directory goes away during the turn: what is known is listed, and it says partial.
    let id = turns.begin("s", &roots).await.unwrap();
    write(&a, "x", "3\n");
    std::fs::remove_dir_all(&b).unwrap();
    let end = turns.end("s", "t2", Some(&id)).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
    assert_eq!(files(&end), pairs(&[("api/x", "modify")]));
    assert_eq!(end.content.unwrap().skipped, 1);
    assert!(refs(&fx.data).is_empty());

    // It is also missing at the start of the next turn.
    let id = turns.begin("s", &roots).await.unwrap();
    let end = turns.end("s", "t3", Some(&id)).await;
    assert_eq!((end.metadata.status.as_str(), end.content.map(|c| c.skipped)), (TURN_DIFF_PARTIAL, Some(1)));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_recorded_is_unavailable_never_a_wrong_diff() {
    let fx = Fixture::new();
    write(&fx.tree, "x", "1\n");
    let (turns, _) = fx.turns().await;
    let missing = vec![Root::single(fx.temp.0.join("nowhere"))];
    assert!(turns.begin("s", &missing).await.is_err());
    assert!(turns.begin("", &fx.roots()).await.is_err());
    assert!(turns.begin("s", &[]).await.is_err());
    assert_eq!(turns.end("s", "t", None).await.metadata.status, TURN_DIFF_UNAVAILABLE);
    assert_eq!(turns.end("s", "t", Some("unknown")).await.metadata.status, TURN_DIFF_UNAVAILABLE);

    let id = turns.begin("s", &fx.roots()).await.unwrap();
    let other = turns.end("intruder", "t", Some(&id)).await;
    assert_eq!(other.metadata.status, TURN_DIFF_UNAVAILABLE);
    assert_eq!(turns.held(), 1, "another session cannot take the snapshot");
    turns.discard(&id);
    assert_eq!(turns.held(), 0);
    assert!(refs(&fx.data).is_empty());

    // The project is replaced by a link to another directory during the turn.
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    let moved = fx.temp.0.join("moved");
    std::fs::rename(&fx.tree, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &fx.tree).unwrap();
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!((end.metadata.status.as_str(), end.content), (TURN_DIFF_UNAVAILABLE, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_on_one_directory_are_marked_overlapped() {
    let fx = Fixture::new();
    write(&fx.tree, "x", "1\n");
    let (turns, _) = fx.turns().await;
    let one = turns.begin("one", &fx.roots()).await.unwrap();
    turns.track("one", "a", &[&fx.tree]);
    let two = turns.begin("two", &fx.roots()).await.unwrap();
    turns.track("two", "b", &[&fx.tree]);
    assert!(turns.end("one", "a", Some(&one)).await.metadata.overlapped);
    assert!(turns.end("two", "b", Some(&two)).await.metadata.overlapped);
    turns.track("one", "c", &[&fx.tree]);
    assert!(!turns.end("one", "c", None).await.metadata.overlapped);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_end_still_closes_the_turn() {
    let fx = Fixture::new();
    write(&fx.tree, "x", "1\n");
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    turns.track("s", "t", &[&fx.tree]);
    {
        let end = turns.end("s", "t", Some(&id));
        let mut end = std::pin::pin!(end);
        // One poll starts the end; then the caller stops waiting.
        assert!(futures::poll!(end.as_mut()).is_pending());
    }
    assert_eq!((turns.overlaps().open_count(), turns.held()), (0, 0));
    assert!(refs(&fx.data).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn maintenance_leaves_the_refs_of_a_turn_that_is_ending() {
    let fx = Fixture::new();
    write(&fx.tree, "x", "1\n");
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    let held = turns.store.repo(&fx.tree).unwrap().lock().await.unwrap();
    let end = turns.end("s", "t", Some(&id));
    let mut end = std::pin::pin!(end);
    assert!(futures::poll!(end.as_mut()).is_pending());
    assert_eq!(turns.held(), 0, "the snapshot is taken out");
    assert!(turns.live_ids().contains(&id), "and its refs are still wanted");
    drop(held);
    assert_eq!(end.await.metadata.status, TURN_DIFF_COMPLETE);
    assert!(!turns.live_ids().contains(&id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_begin_keeps_no_ref() {
    let fx = Fixture::new();
    let (a, b) = (fx.temp.0.join("a"), fx.temp.0.join("b"));
    write(&a, "x", "1\n");
    write(&b, "x", "1\n");
    let roots = vec![Root { label: "a".into(), path: a }, Root { label: "b".into(), path: b.clone() }];
    let (turns, _) = fx.turns().await;
    turns.warm(&roots).await.unwrap();
    // The second directory is held, so the first is recorded and the call still waits.
    let held = turns.store.repo(&b).unwrap().lock().await.unwrap();
    {
        let begin = turns.begin("s", &roots);
        let mut begin = std::pin::pin!(begin);
        while refs(&fx.data).is_empty() {
            assert!(futures::poll!(begin.as_mut()).is_pending());
            tokio::task::yield_now().await;
        }
    }
    drop(held);
    assert!(refs(&fx.data).is_empty());
    assert_eq!(turns.held(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_crossing_the_size_cap_is_not_reported_deleted_or_added() {
    let fx = Fixture::new();
    write(&fx.tree, "grows", "small\n");
    write(&fx.tree, "shrinks", "x".repeat(100));
    let limits = Limits { max_file_bytes: 64, ..Limits::default() };
    let (turns, _) = fx.turns_with(fx.config(limits).await).await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "grows", "x".repeat(100));
    write(&fx.tree, "shrinks", "small\n");
    write(&fx.tree, "real", "new\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(files(&end), pairs(&[("real", "add")]));
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
    assert_eq!(end.content.unwrap().skipped, 2);
    assert_eq!(turns.baseline("s", &fx.tree.join("grows")).status, BaselineStatus::None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_holds_a_bounded_number_of_snapshots() {
    let fx = Fixture::new();
    write(&fx.tree, "x", "1\n");
    let limits = Limits { max_turns_per_session: 2, ..Limits::default() };
    let (turns, clock) = fx.turns_with(fx.config(limits).await).await;
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(turns.begin("s", &fx.roots()).await.unwrap());
        clock.advance(Duration::from_secs(1));
    }
    assert_eq!(turns.held(), 2);
    assert_eq!(refs(&fx.data).len(), 2);
    assert_eq!(turns.end("s", "t", Some(&ids[0])).await.metadata.status, TURN_DIFF_UNAVAILABLE);
    assert_eq!(turns.end("s", "t", Some(&ids[3])).await.metadata.status, TURN_DIFF_COMPLETE);
}

fn objects(shadow: &Path) -> usize {
    let out = git(shadow, &["--git-dir=.", "cat-file", "--batch-all-objects", "--batch-check"]);
    out.iter().filter(|b| **b == b'\n').count()
}

#[tokio::test(flavor = "multi_thread")]
async fn maintenance_prunes_what_nothing_holds() {
    let fx = Fixture::new();
    write(&fx.tree, "x", "1\n");
    let (turns, clock) = fx.turns().await;
    let shadow = fx.data.join("snapshots").join(crate::repo::project_key(&fx.tree).unwrap().0);

    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "x", "2\n");
    turns.end("s", "t", Some(&id)).await;
    write(&fx.tree, "x", "3\n");
    let kept = turns.begin("s", &fx.roots()).await.unwrap();
    // A ref no snapshot holds, as a host that was killed leaves it.
    std::fs::create_dir_all(shadow.join("refs/fugue/cp/left-over")).unwrap();
    std::fs::write(
        shadow.join("refs/fugue/cp/left-over/before"),
        std::fs::read(shadow.join(format!("refs/fugue/cp/{kept}/before"))).unwrap(),
    )
    .unwrap();
    let before = objects(&shadow);

    let report = turns.maintain().await.unwrap();
    assert_eq!((report.packed.len(), report.removed.len(), report.expired), (1, 0, 0));
    assert!(objects(&shadow) < before, "the earlier contents are pruned");
    assert_eq!(refs(&fx.data), vec![format!("{kept}/before")]);
    let end = turns.end("s", "t2", Some(&kept)).await;
    assert_eq!(end.metadata.status, TURN_DIFF_COMPLETE, "the held snapshot can still be compared");

    // Old snapshots expire, and a shadow nobody used for the retention is removed.
    let old = turns.begin("s", &fx.roots()).await.unwrap();
    clock.advance(Duration::from_secs(40 * 24 * 60 * 60));
    let report = turns.maintain().await.unwrap();
    assert_eq!((report.expired, report.removed.len()), (1, 1));
    assert!(!shadow.exists());
    assert_eq!(turns.end("s", "t3", Some(&old)).await.metadata.status, TURN_DIFF_UNAVAILABLE);
}

#[tokio::test(flavor = "multi_thread")]
async fn maintenance_removes_shadows_that_are_not_wanted() {
    let fx = Fixture::new();
    let (gone, big) = (fx.temp.0.join("gone"), fx.temp.0.join("big"));
    write(&gone, "x", "1\n");
    write(&big, "x", "1\n".repeat(5000));
    let limits = Limits { max_project_bytes: 1, ..Limits::default() };
    let (turns, clock) = fx.turns_with(fx.config(limits).await).await;
    let id = turns.begin("s", &[Root::single(&big)]).await.unwrap();
    turns.warm(&[Root::single(&gone)]).await.unwrap();
    std::fs::remove_dir_all(&gone).unwrap();
    clock.advance(Duration::from_secs(8 * 24 * 60 * 60));
    // A held snapshot keeps its shadow even over the ceiling.
    let report = turns.maintain().await.unwrap();
    assert_eq!((report.removed.len(), report.packed.len()), (1, 1));
    turns.discard(&id);
    let report = turns.maintain().await.unwrap();
    assert_eq!((report.removed.len(), report.oversized.len()), (0, 1));
    assert_eq!(std::fs::read_dir(fx.data.join("snapshots")).unwrap().count(), 1);

    // A removed shadow is made again, also one maintenance found without its project's name.
    let shadow = fx.data.join("snapshots").join(crate::repo::project_key(&big).unwrap().0);
    std::fs::remove_dir_all(&shadow).unwrap();
    std::fs::create_dir_all(&shadow).unwrap();
    turns.maintain().await.unwrap();
    assert!(turns.begin("s", &[Root::single(&big)]).await.is_ok());
}

/// The host drives these from tasks of a multi-threaded runtime.
#[tokio::test]
async fn the_calls_can_be_moved_between_threads() {
    fn send<T: Send>(_: T) {}
    fn shared<T: Send + Sync>() {}
    shared::<crate::turns::Turns>();
    let fx = Fixture::new();
    let (turns, _) = fx.turns().await;
    let roots = fx.roots();
    send(turns.warm(&roots));
    send(turns.begin("s", &roots));
    send(turns.end("s", "t", None));
    send(turns.maintain());
}
