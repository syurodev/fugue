//! What the user's git ignores is never copied, wherever the rule lives, and finding those rules
//! follows no `.git` to somewhere else.

use std::path::Path;

use fugue_transcript::TURN_DIFF_PARTIAL;

use super::{git, held, turns, write, Engine, Fixture};
use crate::limits::Limits;
use crate::store::Store;
use crate::turns::Root;

const SECRET: &str = "TOKEN-THAT-MUST-STAY";

fn commit(repo: &Path) {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "x"]);
}

/// An engine on `dir`, a directory inside the fixture's tree or beside it.
async fn engine_on(fx: &Fixture, dir: &Path) -> Engine {
    Engine::new(Store::new(fx.config(Limits::default()).await), dir).await
}

/// The paths a snapshot of `dir` holds, and that the secret is in no object.
async fn recorded(fx: &Fixture, dir: &Path) -> Vec<String> {
    let engine = engine_on(fx, dir).await;
    let taken = engine.snap().await;
    assert!(!held(&engine.repo.git_dir, SECRET), "an ignored file was copied");
    engine.paths(&taken.tree)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rules_above_a_session_directory_apply_to_it() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, ".gitignore", ".env\n/sub/anchored\nbuild/\n");
    write(&fx.tree, "sub/.env", SECRET);
    write(&fx.tree, "sub/anchored", SECRET);
    write(&fx.tree, "sub/inner/anchored", "kept\n");
    write(&fx.tree, "sub/a", "a\n");
    // Tracked by the user's git, so recorded whatever the rules and the deny list say.
    write(&fx.tree, "sub/build/tracked", "t\n");
    git(&fx.tree, &["add", "-f", "sub/build/tracked"]);
    assert_eq!(recorded(&fx, &fx.tree.join("sub")).await, ["a", "build/tracked", "inner/anchored"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_exclude_file_of_the_users_repository_applies() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, ".git/info/exclude", "private.txt\n/sub/also\n");
    write(&fx.tree, "private.txt", SECRET);
    write(&fx.tree, "sub/private.txt", SECRET);
    write(&fx.tree, "sub/also", SECRET);
    write(&fx.tree, "a", "a\n");
    assert_eq!(recorded(&fx, &fx.tree).await, ["a"]);
    let sub = fx.tree.join("sub");
    write(&sub, "b", "b\n");
    assert_eq!(recorded(&fx, &sub).await, ["b"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_working_tree_takes_the_rules_of_its_repository() {
    let fx = Fixture::new();
    let main = fx.temp.0.join("main");
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q"]);
    write(&main, "a", "a\n");
    commit(&main);
    std::fs::remove_dir_all(&fx.tree).unwrap();
    git(&main, &["worktree", "add", "-q", fx.tree.to_str().unwrap()]);
    write(&main, ".git/info/exclude", "private\n");
    write(&fx.tree, "private", SECRET);
    assert_eq!(recorded(&fx, &fx.tree).await, ["a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_ignored_after_it_was_recorded_is_dropped_from_the_shadow() {
    for repository in [false, true] {
        let fx = Fixture::new();
        if repository {
            git(&fx.tree, &["init", "-q"]);
        }
        write(&fx.tree, ".env", SECRET);
        write(&fx.tree, "a", "a\n");
        let engine = fx.engine().await;
        // Both ways into the object store: the first snapshot of many files is a pack.
        for n in 0..300 {
            write(&fx.tree, &format!("many/{n}"), format!("{n}\n"));
        }
        let first = engine.snap().await;
        assert!(held(&engine.repo.git_dir, SECRET));
        engine.repo.drop_checkpoint("cp0").unwrap();
        write(&fx.tree, ".gitignore", ".env\n");
        let second = engine.snap().await;
        assert!(!engine.paths(&second.tree).contains(&".env".to_owned()));
        assert!(!held(&engine.repo.git_dir, SECRET), "the old blob is still there, repository: {repository}");
        assert_ne!(first.tree, second.tree);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_added_during_a_turn_is_not_a_deletion() {
    let fx = Fixture::new();
    write(&fx.tree, ".env", "k\n");
    write(&fx.tree, "a", "1\n");
    let (turns, _) = fx.turns().await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, ".gitignore", ".env\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
    assert_eq!(end.metadata.files_deleted, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_git_file_that_points_elsewhere_is_not_followed() {
    let fx = Fixture::new();
    // Another repository of the user's, which tracks a file of the same name.
    let other = fx.temp.0.join("other");
    write(&other, "build/key", "x\n");
    git(&other, &["init", "-q"]);
    commit(&other);
    write(&fx.tree, ".git", format!("gitdir: {}\n", other.join(".git").display()));
    write(&fx.tree, "build/key", SECRET);
    write(&fx.tree, "a", "a\n");
    let engine = fx.engine().await;
    let taken = engine.snap().await;
    assert_eq!(engine.paths(&taken.tree), ["a"]);
    assert!(taken.incomplete, "what the tree's git tracks is not known");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_plain_global_excludes_setting_is_read() {
    let fx = Fixture::new();
    write(&fx.home, ".gitconfig", "[core]\n\texcludesfile = ~/mine\n[include]\n\tpath = more\n");
    write(&fx.home, "more", "[core]\n\texcludesfile = ~/theirs\n");
    write(&fx.home, "mine", "private\n");
    write(&fx.home, "theirs", "a\n");
    write(&fx.tree, "private", SECRET);
    write(&fx.tree, "a", "a\n");
    assert_eq!(recorded(&fx, &fx.tree).await, ["a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_that_ignores_everything_is_not_the_projects_repository() {
    let fx = Fixture::new();
    let project = fx.home.join("project");
    git(&fx.home, &["init", "-q"]);
    write(&fx.home, ".gitignore", "*\n");
    write(&project, "a", "a\n");
    let (turns, _) = turns(fx.config(Limits::default()).await);
    let id = turns.begin("s", &[Root::single(&project)]).await.unwrap();
    write(&project, "a", "2\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(end.content.map(|c| (c.files.len(), c.skipped)), Some((1, 0)));
}
