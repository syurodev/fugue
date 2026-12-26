//! The guards a single turn shows: what the scan says it covered, what counts against the ceiling,
//! what is protected, and which directories count as repositories of their own.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_transcript::{TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL};

use super::stubs::{files, key, mkfifo};
use super::{git, held, shadow, turns, write, Fixture};
use crate::limits::Limits;
use crate::turns::{BaselineStatus, TurnEnd, BASELINE_FILE_CAP};
use crate::NestedBounds;

const SECRET: &str = "TOKEN-THAT-MUST-STAY";

async fn turn(fx: &Fixture, work: impl FnOnce()) -> TurnEnd {
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    work();
    turns.end("s", "t", Some(&id)).await
}

fn commit(repo: &std::path::Path) {
    git(repo, &["init", "-q"]);
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "x"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_git_takes_for_binary_is_not_counted_as_scanned() {
    for before in [None, Some("1\n")] {
        let fx = Fixture::new();
        if let Some(text) = before {
            write(&fx.tree, "a", text);
        }
        let end = turn(&fx, || write(&fx.tree, "a", format!("K={}\n\0", key()))).await;
        assert!(end.notice.is_none() && end.scan_incomplete);
    }
    // Also in the notice of what the scan did find.
    let fx = Fixture::new();
    let end = turn(&fx, || {
        write(&fx.tree, "a", format!("K={}\n", key()));
        write(&fx.tree, "b", "\0");
    })
    .await;
    assert!(end.notice.unwrap().0.scan_incomplete && end.scan_incomplete);
}

#[tokio::test(flavor = "multi_thread")]
async fn characters_that_are_not_seen_are_escaped_in_the_notice() {
    let fx = Fixture::new();
    let name = "a\u{200b}b\u{61c}c\u{2028}d\u{2029}e\u{ad}";
    let end = turn(&fx, || write(&fx.tree, name, format!("K={}\n", key()))).await;
    let text = end.notice.unwrap().1.text;
    assert!(text.contains("a\\u{200b}b\\u{61c}c\\u{2028}d\\u{2029}e\\u{ad}:1"), "{text}");
}

/// Six files the user tracks, then `limit` as the ceiling.
async fn tracked(fx: &Fixture, max_files: usize, change: impl FnOnce()) -> Option<Code> {
    git(&fx.tree, &["init", "-q"]);
    for n in 0..6 {
        write(&fx.tree, &format!("f{n}.dat"), "1\n");
    }
    git(&fx.tree, &["add", "-A"]);
    change();
    let (turns, _) = turns(fx.config(Limits { max_files, ..Limits::default() }).await);
    turns.begin("s", &fx.roots()).await.err().map(|err| err.code())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ceiling_counts_the_tracked_files_that_are_there() {
    // Not on the disk, as with a sparse checkout.
    let fx = Fixture::new();
    let sparse = || (0..4).for_each(|n| std::fs::remove_file(fx.tree.join(format!("f{n}.dat"))).unwrap());
    assert_eq!(tracked(&fx, 3, sparse).await, None);
    // There, though a rule hides them from the listing.
    let fx = Fixture::new();
    assert_eq!(tracked(&fx, 5, || write(&fx.tree, ".gitignore", "*.dat\n")).await, Some(Code::FailedPrecondition));
}

#[test]
fn a_call_that_is_dropped_stops_the_work_on_its_threads() {
    let cancel = crate::repo::Cancel::new();
    let seen = Arc::clone(&cancel.0);
    drop(cancel);
    assert!(seen.load(Ordering::Relaxed));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tracked_file_in_a_protected_directory_is_not_read() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, "private/key", SECRET);
    write(&fx.tree, "a", "1\n");
    git(&fx.tree, &["add", "-A"]);
    let mut config = fx.config(Limits::default()).await;
    config.protected.push(fx.tree.join("private"));
    let (turns, _) = turns(config);
    turns.begin("s", &fx.roots()).await.unwrap();
    assert!(!held(&shadow(&fx.data, &fx.tree), SECRET));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_protected_git_directory_of_the_user_is_not_read() {
    for linked in [false, true] {
        let fx = Fixture::new();
        let mut protected = fx.tree.join(".git");
        if linked {
            let main = fx.temp.0.join("main");
            write(&main, "a", "1\n");
            commit(&main);
            std::fs::remove_dir_all(&fx.tree).unwrap();
            git(&main, &["worktree", "add", "-q", "--detach", fx.tree.to_str().unwrap()]);
            // The working tree's own part alone: what it shares with the others is not protected.
            protected = main.join(".git/worktrees/work");
        } else {
            write(&fx.tree, "a", "1\n");
            commit(&fx.tree);
        }
        let mut config = fx.config(Limits::default()).await;
        config.protected.push(protected);
        let (turns, _) = turns(config);
        let id = turns.begin("s", &fx.roots()).await.unwrap();
        write(&fx.tree, "a", "2\n");
        assert_eq!(turns.end("s", "t", Some(&id)).await.metadata.status, TURN_DIFF_PARTIAL, "linked: {linked}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_git_directory_of_a_working_tree_that_does_not_point_back_is_not_read() {
    let fx = Fixture::new();
    let other = fx.temp.0.join("other");
    write(&other, "a", "1\n");
    commit(&other);
    write(&other, ".git/worktrees/w/HEAD", "ref: refs/heads/main\n");
    write(&other, ".git/worktrees/w/commondir", "../..\n");
    write(&other, ".git/worktrees/w/gitdir", format!("{}\n", other.join("a").display()));
    write(&fx.tree, ".git", format!("gitdir: {}\n", other.join(".git/worktrees/w").display()));
    write(&fx.tree, "a", "1\n");
    let end = turn(&fx, || write(&fx.tree, "a", "2\n")).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_working_tree_inside_the_directory_is_left_out_without_a_word() {
    for forged in [false, true] {
        let fx = Fixture::new();
        write(&fx.tree, "a", "1\n");
        commit(&fx.tree);
        git(&fx.tree, &["worktree", "add", "-q", "--detach", "wt"]);
        if forged {
            // Nothing points back to it, so it is a directory that hides its files.
            write(&fx.tree, ".git/worktrees/wt/gitdir", format!("{}\n", fx.tree.join("a").display()));
        }
        let end = turn(&fx, || write(&fx.tree, "a", "2\n")).await;
        let want = if forged { TURN_DIFF_PARTIAL } else { TURN_DIFF_COMPLETE };
        assert_eq!((files(&end), end.metadata.status.as_str()), (vec!["a".to_owned()], want), "forged: {forged}");
        // One that appears during the turn is counted: the agent may work only there.
        let end = turn(&fx, || {
            git(&fx.tree, &["worktree", "add", "-q", "--detach", "later"]);
        })
        .await;
        assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL, "forged: {forged}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_over_the_editors_limit_has_no_baseline_content() {
    let fx = Fixture::new();
    let large = "x\n".repeat(usize::try_from(BASELINE_FILE_CAP).unwrap() / 2 + 1);
    write(&fx.tree, "a", &large);
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "a", format!("{large}y\n"));
    turns.end("s", "t", Some(&id)).await;
    let view = turns.baseline("s", &fx.tree.join("a"));
    assert_eq!((view.status, view.content.len()), (BaselineStatus::TooLarge, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_global_excludes_setting_that_names_a_fifo_is_no_rules() {
    let fx = Fixture::new();
    let fifo = fx.temp.0.join("fifo");
    mkfifo(&fifo);
    write(&fx.home, ".gitconfig", format!("[core]\n\texcludesfile = {}\n", fifo.display()));
    write(&fx.tree, "a", "1\n");
    let (turns, _) = fx.turns().await;
    turns.begin("s", &fx.roots()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_takes_as_many_repositories_as_a_session_has() {
    let fx = Fixture::new();
    let add = |from: usize, to: usize| {
        for n in from..to {
            write(&fx.tree, &format!("r{n:02}/.git/HEAD"), "ref: refs/heads/main\n");
        }
    };
    add(0, 44);
    let (turns, _) = fx.turns().await;
    let found = turns.nested_repositories(&fx.tree, NestedBounds::default()).await.unwrap();
    assert_eq!((found.paths.len(), found.truncated), (44, false));
    add(44, 65);
    let found = turns.nested_repositories(&fx.tree, NestedBounds::default()).await.unwrap();
    assert_eq!((found.paths.len(), found.truncated), (64, true));
}
