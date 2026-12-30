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

/// A turn of `session` on `roots`, `write` run while it is open.
async fn turn_of(turns: &Turns, session: &str, roots: &[Root], write: impl FnOnce()) {
    let id = turns.begin(session, roots).await.unwrap();
    write();
    turns.end(session, "t", Some(&id)).await;
}

/// `a` changed it first; then `b` does, and either keeps nothing of it or is closed.
#[tokio::test(flavor = "multi_thread")]
async fn a_later_change_by_another_session_takes_an_older_baseline_off_the_list() {
    for keeps_it in [false, true] {
        let fx = Fixture::new();
        write(&fx.tree, "x", "1\n");
        write(&fx.tree, "other", "1\n");
        let (turns, _) = fx.turns().await;
        turn_of(&turns, "a", &fx.roots(), || {
            write(&fx.tree, "x", "2\n");
            write(&fx.tree, "other", "2\n");
        })
        .await;
        turn_of(&turns, "b", &fx.roots(), || {
            // Sixteen files sort before it, so it is past what one turn keeps.
            for n in 0..if keeps_it { 0 } else { 16 } {
                write(&fx.tree, &format!("a{n:02}"), "new\n");
            }
            write(&fx.tree, "x", "3\n");
        })
        .await;
        let x = fx.tree.join("x");
        assert_eq!(turns.baseline_holders(&x), if keeps_it { vec!["b".to_owned()] } else { Vec::new() });
        turns.release_session("b");
        assert!(turns.baseline_holders(&x).is_empty(), "keeps it: {keeps_it}");
        // A tab of the older session is still answered, and a file b left alone is still listed.
        assert_eq!(turns.baseline("a", &x).status, BaselineStatus::Available);
        assert_eq!(turns.baseline_holders(&fx.tree.join("other")), ["a"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_could_not_record_a_directory_overtakes_what_is_below_it() {
    // The second turn's directory is gone at its end: once all of them, once one of two.
    for alone in [true, false] {
        let fx = Fixture::new();
        let gone = fx.temp.0.join("gone");
        write(&gone, "x", "1\n");
        write(&fx.tree, "y", "1\n");
        let (turns, _) = fx.turns().await;
        let both = [Root::single(&fx.tree), Root { label: "gone".to_owned(), path: gone.clone() }];
        turn_of(&turns, "a", &both, || {
            write(&gone, "x", "2\n");
            write(&fx.tree, "y", "2\n");
        })
        .await;
        let roots = if alone { &both[1..] } else { &both[..] };
        turn_of(&turns, "b", roots, || std::fs::remove_dir_all(&gone).unwrap()).await;
        assert!(turns.baseline_holders(&gone.join("x")).is_empty(), "alone: {alone}");
        assert_eq!(turns.baseline_holders(&fx.tree.join("y")), ["a"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_the_turn_did_not_record_keeps_no_older_baseline() {
    let fx = Fixture::new();
    let inner = fx.tree.join("inner");
    write(&inner, "x", "1\n");
    git(&inner, &["init", "-q"]);
    write(&fx.tree, "y", "1\n");
    let (turns, _) = fx.turns().await;
    let both = [Root::single(&fx.tree), Root { label: "inner".to_owned(), path: inner.clone() }];
    let x = inner.join("x");
    for session in ["a", "b"] {
        turn_of(&turns, session, &both, || write(&inner, "x", format!("{session}\n"))).await;
    }
    // Recorded as a directory of its own and left alone: its baseline stands.
    turn_of(&turns, "b", &both, || write(&fx.tree, "y", "2\n")).await;
    assert_eq!(turns.baseline("b", &x).status, BaselineStatus::Available);
    // The search for it came too late: the turn may have changed anything in it.
    turn_of(&turns, "b", &fx.roots(), || write(&inner, "x", "3\n")).await;
    assert_eq!(turns.baseline("b", &x).status, BaselineStatus::None);
    assert!(turns.baseline_holders(&x).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_that_failed_at_the_start_keeps_no_older_baseline_of_another_session() {
    // The second turn's directory is gone, or holds more files than a snapshot takes: once as
    // its only directory, once as one of two.
    for (alone, too_big) in [(true, false), (false, false), (true, true), (false, true)] {
        let fx = Fixture::new();
        let (lost, aside) = (fx.temp.0.join("lost"), fx.temp.0.join("aside"));
        write(&lost, "x", "1\n");
        write(&fx.tree, "y", "1\n");
        let (turns, _) = fx.turns_with(fx.config(Limits { max_files: 4, ..Limits::default() }).await).await;
        let both = [Root::single(&fx.tree), Root { label: "lost".to_owned(), path: lost.clone() }];
        turn_of(&turns, "a", &both, || {
            write(&lost, "x", "2\n");
            write(&fx.tree, "y", "2\n");
        })
        .await;
        if too_big {
            (0..8).for_each(|n| write(&lost, &format!("more{n}"), "1\n"));
        } else {
            std::fs::rename(&lost, &aside).unwrap();
        }
        let roots = if alone { &both[1..] } else { &both[..] };
        let id = turns.begin("b", roots).await;
        assert_eq!(id.is_err(), alone, "too big: {too_big}");
        if !too_big {
            std::fs::rename(&aside, &lost).unwrap();
        }
        write(&lost, "x", "3\n");
        turns.end("b", "t", id.ok().as_deref()).await;
        assert!(turns.baseline_holders(&lost.join("x")).is_empty(), "alone: {alone}, too big: {too_big}");
        assert_eq!(turns.baseline_holders(&fx.tree.join("y")), ["a"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_lost_one_directory_at_its_start_and_the_other_at_its_end_overtakes_both() {
    let fx = Fixture::new();
    let (lost, aside) = (fx.temp.0.join("lost"), fx.temp.0.join("aside"));
    write(&lost, "x", "1\n");
    let (turns, _) = fx.turns().await;
    let both = [Root::single(&fx.tree), Root { label: "lost".to_owned(), path: lost.clone() }];
    turn_of(&turns, "a", &both, || write(&lost, "x", "2\n")).await;
    std::fs::rename(&lost, &aside).unwrap();
    let id = turns.begin("b", &both).await.unwrap();
    std::fs::rename(&aside, &lost).unwrap();
    std::fs::remove_dir_all(&fx.tree).unwrap();
    turns.end("b", "t", Some(&id)).await;
    assert!(turns.baseline_holders(&lost.join("x")).is_empty());
}
