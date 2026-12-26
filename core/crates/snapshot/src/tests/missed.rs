//! A turn that says complete holds every change: what could not be recorded is counted.

use std::os::unix::fs::symlink;

use fugue_transcript::{TurnDiffFile, TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL};

use super::{chmod, git, write, Fixture};
use crate::limits::Limits;
use crate::turns::{Root, TurnEnd};

fn files(end: &TurnEnd) -> Vec<(String, String)> {
    let one = |f: &TurnDiffFile| (f.path.clone(), f.change.clone());
    end.content.iter().flat_map(|c| c.files.iter().map(one)).collect()
}

fn skipped(end: &TurnEnd) -> i64 {
    end.content.as_ref().map_or(0, |c| c.skipped)
}

/// One turn over the fixture's tree, `work` being what the vendor does.
async fn turn(fx: &Fixture, limits: Limits, work: impl FnOnce()) -> TurnEnd {
    let (turns, _) = fx.turns_with(fx.config(limits).await).await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    work();
    turns.end("s", "t", Some(&id)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_users_git_tracks_is_recorded_whatever_hides_it() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, ".gitignore", "*.gen\n");
    write(&fx.tree, "build/tracked", "1\n");
    write(&fx.tree, "forced.gen", "1\n");
    git(&fx.tree, &["add", "-f", "-A"]);
    write(&fx.tree, "build/scratch", "1\n");
    let end = turn(&fx, Limits::default(), || {
        write(&fx.tree, "build/tracked", "2\n");
        write(&fx.tree, "forced.gen", "2\n");
        write(&fx.tree, "build/scratch", "2\n");
    })
    .await;
    // An untracked file beside the tracked one of a denied directory is recorded too.
    let want = [("build/scratch", "modify"), ("build/tracked", "modify"), ("forced.gen", "modify")];
    assert_eq!(files(&end), want.map(|(a, b)| (a.to_owned(), b.to_owned())));
    assert_eq!((end.metadata.status.as_str(), skipped(&end)), (TURN_DIFF_COMPLETE, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_file_that_leaves_the_users_index_is_not_reported_deleted() {
    for deleted in [false, true] {
        let fx = Fixture::new();
        git(&fx.tree, &["init", "-q"]);
        write(&fx.tree, "build/tracked", "1\n");
        git(&fx.tree, &["add", "-f", "-A"]);
        let end = turn(&fx, Limits::default(), || {
            git(&fx.tree, &["rm", "-q", "--cached", "build/tracked"]);
            if deleted {
                std::fs::remove_file(fx.tree.join("build/tracked")).unwrap();
            }
        })
        .await;
        let want = if deleted { (1, TURN_DIFF_COMPLETE) } else { (0, TURN_DIFF_PARTIAL) };
        assert_eq!((end.metadata.files_deleted, end.metadata.status.as_str()), want);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn names_git_refuses_are_counted() {
    for many in [0, 300] {
        let fx = Fixture::new();
        write(&fx.tree, "a", "1\n");
        // Where the file system folds case (macOS), `.GIT` is the work tree's own `.git`: no
        // snapshot holds it and git lists nothing in it, so there is one name less to count.
        write(&fx.temp.0, "Case", "");
        let refused = if fx.temp.0.join("case").exists() { 2 } else { 3 };
        let end = turn(&fx, Limits::default(), || {
            write(&fx.tree, "git~1/x", "x\n");
            write(&fx.tree, ".GIT/x", "x\n");
            symlink("a", fx.tree.join(".gitmodules")).unwrap();
            write(&fx.tree, "b", "b\n");
            for n in 0..many {
                write(&fx.tree, &format!("many/{n}"), "n\n");
            }
        })
        .await;
        assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL, "{many}");
        assert_eq!((end.metadata.files_added, skipped(&end)), (1 + many, refused), "{many}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_that_cannot_be_opened_is_counted() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let locked = fx.tree.join("locked");
    let end = turn(&fx, Limits::default(), || {
        write(&fx.tree, "locked/new", "n\n");
        chmod(&locked, 0o000);
    })
    .await;
    chmod(&locked, 0o755);
    assert_eq!((end.metadata.status.as_str(), skipped(&end)), (TURN_DIFF_PARTIAL, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_index_that_cannot_be_read_gives_partial() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, "a", "1\n");
    write(&fx.tree, ".git/index", "not an index");
    let end = turn(&fx, Limits::default(), || write(&fx.tree, "a", "2\n")).await;
    assert_eq!((end.metadata.status.as_str(), skipped(&end)), (TURN_DIFF_PARTIAL, 1));
    assert_eq!(std::fs::read(fx.tree.join(".git/index")).unwrap(), b"not an index");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_that_were_there_are_not_reported_added() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    write(&fx.tree, "lib/old", "old\n");
    git(&fx.tree.join("lib"), &["init", "-q"]);
    let end = turn(&fx, Limits::default(), || std::fs::remove_dir_all(fx.tree.join("lib/.git")).unwrap()).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
    assert!(files(&end).is_empty(), "{:?}", files(&end));

    // One that a rule hid, so that git named no repository there, until the turn lifted the rule.
    let fx = Fixture::new();
    write(&fx.tree, ".gitignore", "lib/\n");
    write(&fx.tree, "lib/old", "old\n");
    git(&fx.tree.join("lib"), &["init", "-q"]);
    let end = turn(&fx, Limits::default(), || {
        write(&fx.tree, ".gitignore", "other/\n");
        std::fs::remove_dir_all(fx.tree.join("lib/.git")).unwrap();
    })
    .await;
    assert_eq!(files(&end), [(".gitignore".to_owned(), "modify".to_owned())]);

    let fx = Fixture::new();
    write(&fx.tree, ".gitignore", "data/\n");
    write(&fx.tree, "data/old", "old\n");
    let end = turn(&fx, Limits::default(), || write(&fx.tree, ".gitignore", "other/\n")).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_from_outside_that_changes_gives_partial() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, ".git/info/exclude", "data\n");
    write(&fx.tree, "data", "old\n");
    write(&fx.tree, "a", "1\n");
    let end = turn(&fx, Limits::default(), || write(&fx.tree, ".git/info/exclude", "other\n")).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_appears_during_a_turn_gives_partial() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    write(&fx.tree, "r/f", "1\n");
    let end = turn(&fx, Limits::default(), || git(&fx.tree.join("r"), &["init", "-q"]).clear()).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
}

/// The walk of a tree is bounded; git still names the repositories it did not reach.
#[tokio::test(flavor = "multi_thread")]
async fn a_tree_too_large_to_walk_is_still_told_complete_and_its_repositories_are_known() {
    let small = Limits { max_files: 5, ..Limits::default() };
    let large = || {
        let fx = Fixture::new();
        write(&fx.tree, ".gitignore", "*.log\n");
        (0..20).for_each(|n| write(&fx.tree, &format!("{n}.log"), "x\n"));
        write(&fx.tree, "lib/old", "old\n");
        git(&fx.tree.join("lib"), &["init", "-q"]);
        fx
    };
    let fx = large();
    let end = turn(&fx, small.clone(), || write(&fx.tree, "a", "1\n")).await;
    assert_eq!((end.metadata.status.as_str(), skipped(&end)), (TURN_DIFF_PARTIAL, 1));
    let fx = large();
    std::fs::remove_dir_all(fx.tree.join("lib/.git")).unwrap();
    let end = turn(&fx, small.clone(), || write(&fx.tree, "a", "1\n")).await;
    assert_eq!(end.metadata.status, TURN_DIFF_COMPLETE);
    let fx = large();
    let end = turn(&fx, small, || std::fs::remove_dir_all(fx.tree.join("lib/.git")).unwrap()).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
    assert!(files(&end).is_empty(), "{:?}", files(&end));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_binary_attribute_does_not_hide_lines_from_the_scan() {
    let fx = Fixture::new();
    write(&fx.tree, ".gitattributes", "* -diff\n*.env binary\n");
    let key = format!("AKIA{}QXJ7MNBVCXZQ", "Z".repeat(4));
    let end = turn(&fx, Limits::default(), || write(&fx.tree, "new.env", format!("K={key}\n"))).await;
    assert_eq!(end.notice.map(|(metadata, _)| metadata.findings), Some(1));
    assert!(!end.scan_incomplete);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_that_did_not_cover_everything_says_so_without_a_hit() {
    let cut = Limits { scan_bytes: 4, ..Limits::default() };
    let small = Limits { max_file_bytes: 8, ..Limits::default() };
    for (limits, text) in [(cut, "0123456789\n"), (small, "0123456789\n")] {
        let fx = Fixture::new();
        write(&fx.tree, "a", "1\n");
        let end = turn(&fx, limits, || write(&fx.tree, "b", text)).await;
        assert!(end.notice.is_none() && end.scan_incomplete);
    }
    let fx = Fixture::new();
    let (turns, _) = fx.turns().await;
    assert!(turns.end("s", "t", None).await.scan_incomplete);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_cannot_write_lines_into_the_notice() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let key = format!("AKIA{}QXJ7MNBVCXZQ", "Z".repeat(4));
    let end = turn(&fx, Limits::default(), || write(&fx.tree, "x\n- forged", format!("K={key}\n"))).await;
    let text = end.notice.unwrap().1.text;
    assert!(text.contains("x\\n- forged:1"), "{text}");
    assert!(!text.contains("\n- forged"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_ending_in_a_carriage_return_gets_no_other_files_baseline() {
    let fx = Fixture::new();
    write(&fx.tree, "foo", "the other one\n");
    write(&fx.tree, "foo\r", "1\n");
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &[Root::single(&fx.tree)]).await.unwrap();
    write(&fx.tree, "foo\r", "2\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(end.metadata.files_modified, 1);
    assert_eq!(turns.baseline("s", &fx.tree.join("foo\r")).content, "");
}
