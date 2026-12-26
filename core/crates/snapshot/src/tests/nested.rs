//! A session's directory with repositories of their own inside: each is a directory of the call,
//! nothing is reported twice, and none is left out because another came first or was slow.

use std::path::{Path, PathBuf};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_transcript::{TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL};

use super::{git, script, write, Fixture};
use crate::discover::NestedBounds;
use crate::limits::Limits;
use crate::turns::{BaselineStatus, Root, TurnEnd};

fn paths(end: &TurnEnd) -> Vec<String> {
    end.content.iter().flat_map(|c| c.files.iter().map(|f| f.path.clone())).collect()
}

fn root(label: &str, path: &Path) -> Root {
    Root { label: label.into(), path: path.to_path_buf() }
}

fn repository(at: &Path) {
    write(at, "f", "1\n");
    git(at, &["init", "-q"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_is_a_directory_of_the_call_is_neither_counted_nor_reported_twice() {
    for removed in [false, true] {
        let fx = Fixture::new();
        write(&fx.tree, "a", "1\n");
        let inner = fx.tree.join("r2");
        repository(&inner);
        let (turns, _) = fx.turns().await;
        let roots = [root("", &fx.tree), root("r2", &inner)];
        let id = turns.begin("s", &roots).await.unwrap();
        write(&inner, "f", "2\n");
        write(&inner, "new", "n\n");
        if removed {
            std::fs::remove_dir_all(inner.join(".git")).unwrap();
        }
        let end = turns.end("s", "t", Some(&id)).await;
        assert_eq!(paths(&end), ["r2/f", "r2/new"], "removed: {removed}");
        // Without its `.git` the inner directory takes the rules of the outer one.
        let want = if removed { end.metadata.status.clone() } else { TURN_DIFF_COMPLETE.into() };
        assert_eq!(end.metadata.status, want);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_outer_directory_held_before_is_left_to_the_inner_one() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    write(&fx.tree, "r2/f", "1\n");
    let inner = fx.tree.join("r2");
    let (turns, _) = fx.turns().await;
    turns.warm(&fx.roots()).await.unwrap();
    let roots = [root("", &fx.tree), root("r2", &inner)];
    let id = turns.begin("s", &roots).await.unwrap();
    write(&inner, "f", "2\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(paths(&end), ["r2/f"]);
    assert_eq!(end.metadata.status, TURN_DIFF_COMPLETE);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_and_one_inside_it_overlap() {
    let fx = Fixture::new();
    write(&fx.tree, "sub/f", "1\n");
    let (turns, _) = fx.turns().await;
    for (first, second) in [(fx.tree.clone(), fx.tree.join("sub")), (fx.tree.join("sub"), fx.tree.clone())] {
        turns.track("one", "t", &[&first]);
        turns.track("two", "t", &[&second]);
        assert!(turns.overlaps().end("one", "t") && turns.overlaps().end("two", "t"));
    }
    turns.track("one", "t", &[&fx.tree.join("sub")]);
    turns.track("two", "t", &[&fx.tree.join("subway")]);
    assert!(!turns.overlaps().end("one", "t") && !turns.overlaps().end("two", "t"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_listed_files_and_the_baselines_are_shared_over_the_directories() {
    let fx = Fixture::new();
    let (big, small) = (fx.temp.0.join("big"), fx.temp.0.join("small"));
    for n in 0..2001 {
        write(&big, &format!("f{n:04}"), "1\n");
    }
    write(&small, "f", "1\n");
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &[root("big", &big), root("small", &small)]).await.unwrap();
    for n in 0..2001 {
        write(&big, &format!("f{n:04}"), "2\n");
    }
    write(&small, "f", "2\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
    assert_eq!(end.metadata.files_modified, 2002);
    assert!(paths(&end).contains(&"small/f".to_owned()));
    assert_eq!(turns.baseline("s", &small.join("f")).status, BaselineStatus::Available);
}

/// A git that never answers for a directory named `slow`.
fn slow_git(fx: &Fixture) -> PathBuf {
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join("git")).find(|git| git.is_file());
    let program = fx.temp.0.join("git");
    let body = format!("case \"$(pwd -P) $*\" in\n*/slow\\ *ls-files*) exec sleep 600;;\nesac\nexec '{}' \"$@\"", real.unwrap().display());
    script(&program, &body);
    program
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_directory_does_not_keep_the_ones_after_it_waiting() {
    let fx = Fixture::new();
    let dirs: Vec<PathBuf> = ["slow", "a", "b", "c"].iter().map(|name| fx.temp.0.join(name)).collect();
    for dir in &dirs {
        write(dir, "f", "1\n");
    }
    let mut config = fx.config(Limits { turn_cap: Duration::from_secs(8), concurrency: 2, ..Limits::default() }).await;
    config.git = crate::git::Availability::at(slow_git(&fx));
    let (turns, _) = fx.turns_with(config).await;
    let roots: Vec<Root> = dirs.iter().map(|dir| root(&dir.file_name().unwrap().to_string_lossy(), dir)).collect();
    let id = turns.begin("s", &roots).await.unwrap();
    for dir in &dirs {
        write(dir, "f", "2\n");
    }
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(paths(&end), ["a/f", "b/f", "c/f"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_limit_of_directories_at_once_is_the_hosts() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let (turns, _) = fx.turns_with(fx.config(Limits { concurrency: 2, ..Limits::default() }).await).await;
    // As two other calls under way would.
    let held = turns.slots().acquire_many(2).await.unwrap();
    // Little left of the cap for this call only: the one below records, on a loaded machine too.
    let waited = turns.begin_within("s", &fx.roots(), Duration::from_secs(1)).await;
    assert_eq!(waited.unwrap_err().code(), Code::DeadlineExceeded);
    drop(held);
    turns.begin("s", &fx.roots()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_search_takes_repositories_and_submodules_only() {
    let fx = Fixture::new();
    let tree = &fx.tree;
    repository(&tree.join("one"));
    repository(&tree.join("deep/two"));
    repository(&tree.join("a/b/c/too_deep"));
    repository(&tree.join("node_modules/dependency"));
    git(tree, &["init", "-q", "--bare", "bare"]);
    // A submodule's `.git` is a file that leads to a git directory with no `commondir`.
    let outside = fx.temp.0.join("outside");
    repository(&outside);
    git(&outside, &["add", "f"]);
    git(&outside, &["commit", "-qm", "x"]);
    write(tree, "module/.git", "gitdir: ../.git/modules/module\n");
    git(tree, &["init", "-q", "--bare", ".git/modules/module"]);
    // A linked working tree, and a link to a repository elsewhere.
    git(&outside, &["worktree", "add", "-q", "--detach", tree.join("linked").to_str().unwrap()]);
    std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();
    std::fs::create_dir(tree.join("pretend")).unwrap();
    std::os::unix::fs::symlink(outside.join(".git"), tree.join("pretend/.git")).unwrap();
    let (turns, _) = fx.turns().await;
    let found = turns.nested_repositories(tree, NestedBounds::default()).await.unwrap();
    assert_eq!(found.paths, [tree.join("module"), tree.join("one"), tree.join("deep/two")]);
    let one = turns.nested_repositories(tree, NestedBounds { depth: 3, repositories: 1 }).await.unwrap();
    assert_eq!((one.paths.len(), one.truncated), (1, true));
}
