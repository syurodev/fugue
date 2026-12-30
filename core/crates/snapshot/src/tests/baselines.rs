//! What a later turn does to the baseline an earlier one kept, and whose turn started last.

use super::*;
use crate::turns::BaselineStatus;

/// A turn of session `s` on the whole tree, `write` run while it is open.
async fn turn(turns: &Turns, roots: &[Root], name: &str, write: impl FnOnce()) {
    let id = turns.begin("s", roots).await.unwrap();
    write();
    turns.end("s", name, Some(&id)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_file_that_is_not_kept_again_loses_the_earlier_baseline() {
    let fx = Fixture::new();
    write(&fx.tree, "other", "1\n");
    for name in ["past-the-count", "unreadable"] {
        write(&fx.tree, name, "1\n");
    }
    let (turns, _) = fx.turns().await;
    turn(&turns, &fx.roots(), "one", || {
        for name in ["other", "past-the-count", "unreadable"] {
            write(&fx.tree, name, "2\n");
        }
    })
    .await;
    let status = |name: &str| turns.baseline("s", &fx.tree.join(name)).status;
    assert_eq!([status("past-the-count"), status("unreadable")], [BaselineStatus::Available; 2]);
    // Sixteen files sort before it, and the other is no longer a text the host can read.
    turn(&turns, &fx.roots(), "two", || {
        for n in 0..16 {
            write(&fx.tree, &format!("a{n:02}"), "new\n");
        }
        write(&fx.tree, "past-the-count", "3\n");
        write(&fx.tree, "unreadable", b"\xff\n");
    })
    .await;
    assert_eq!([status("past-the-count"), status("unreadable")], [BaselineStatus::None; 2]);
    assert_eq!(turns.baseline("s", &fx.tree.join("other")).turn_id, "one");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_was_not_recorded_leaves_no_earlier_baseline() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let (turns, _) = fx.turns().await;
    let status = || turns.baseline("s", &fx.tree.join("a")).status;
    turn(&turns, &fx.roots(), "one", || write(&fx.tree, "a", "2\n")).await;
    turns.end("s", "two", None).await;
    assert_eq!(status(), BaselineStatus::None);
    turn(&turns, &fx.roots(), "three", || write(&fx.tree, "a", "3\n")).await;
    // One directory of the turn is not there to be recorded: it may hold changes.
    let roots = [Root::single(&fx.tree), Root { label: "gone".to_owned(), path: fx.temp.0.join("gone") }];
    turn(&turns, &roots, "four", || {}).await;
    assert_eq!(status(), BaselineStatus::None);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sessions_that_keep_a_file_are_listed_by_the_start_of_their_turns() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let (turns, _) = fx.turns().await;
    let first = turns.begin("first", &fx.roots()).await.unwrap();
    let second = turns.begin("second", &fx.roots()).await.unwrap();
    write(&fx.tree, "a", "2\n");
    // Ended in the other order.
    turns.end("second", "t", Some(&second)).await;
    turns.end("first", "t", Some(&first)).await;
    assert_eq!(turns.baseline_holders(&fx.tree.join("a")), ["second", "first"]);
    assert!(turns.baseline_holders(&fx.tree.join("b")).is_empty());
}
