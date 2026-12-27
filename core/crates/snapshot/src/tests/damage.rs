//! A shadow repository that was damaged, left with a dead git's files, or handed something that
//! would hold git: a later turn works again, and nothing outside it is touched.

#![allow(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;

use fugue_platform::errcode::Code;
use fugue_transcript::{TURN_DIFF_COMPLETE, TURN_DIFF_UNAVAILABLE};
use rustix::fs::{flock, FlockOperation};

use super::{git, script, shadow, write, Fixture};
use crate::limits::Limits;
use crate::turns::{Root, Turns};

async fn works(turns: &Turns, fx: &Fixture, text: &str) {
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "a", text);
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!((end.metadata.status.as_str(), end.metadata.files_modified), (TURN_DIFF_COMPLETE, 1));
}

fn damage(dir: &Path, how: &str) {
    match how {
        "index" => std::fs::write(dir.join("index"), b"").unwrap(),
        "HEAD" => std::fs::write(dir.join("HEAD"), b"").unwrap(),
        "objects" => std::fs::remove_dir_all(dir.join("objects")).unwrap(),
        other => panic!("{other}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_shadow_repository_is_made_anew() {
    for how in ["index", "HEAD", "objects"] {
        let fx = Fixture::new();
        write(&fx.tree, "a", "1\n");
        let (turns, _) = fx.turns().await;
        works(&turns, &fx, "2\n").await;
        damage(&shadow(&fx.data, &fx.tree), how);
        works(&turns, &fx, "3\n").await;
        assert_eq!(std::fs::read(fx.tree.join("a")).unwrap(), b"3\n");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_object_is_mended_by_the_turn_after_the_one_that_meets_it() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let (turns, _) = fx.turns().await;
    works(&turns, &fx, "2\n").await;
    let oid = String::from_utf8(git(&fx.tree, &["hash-object", "a"])).unwrap();
    let object = shadow(&fx.data, &fx.tree).join("objects").join(&oid[..2]).join(oid[2..].trim());
    std::fs::remove_file(&object).unwrap();
    std::fs::write(&object, b"").unwrap();
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "a", "3\n");
    assert_eq!(turns.end("s", "t", Some(&id)).await.metadata.status, TURN_DIFF_UNAVAILABLE);
    // The damaged content comes back: without a new shadow it could never be compared again.
    write(&fx.tree, "a", "2\n");
    works(&turns, &fx, "4\n").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shadow_repository_a_turn_still_needs_is_not_replaced() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let (turns, _) = fx.turns().await;
    let first = turns.begin("one", &fx.roots()).await.unwrap();
    damage(&shadow(&fx.data, &fx.tree), "index");
    assert_eq!(turns.begin("two", &fx.roots()).await.unwrap_err().code(), Code::Unavailable);
    assert_eq!(turns.end("one", "t", Some(&first)).await.metadata.status, TURN_DIFF_UNAVAILABLE);
    works(&turns, &fx, "2\n").await;
}

fn mkfifo(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fifo_where_git_reads_its_rules_is_refused_before_git_runs() {
    for at in ["sub/.gitignore", "sub/.gitattributes", "nested/.git/HEAD", "../.gitignore"] {
        let fx = Fixture::new();
        let session = fx.tree.join("session");
        write(&session, "a", "1\n");
        git(&fx.tree, &["init", "-q"]);
        mkfifo(&session.join(at));
        let limits = Limits { turn_cap: std::time::Duration::from_secs(20), ..Limits::default() };
        let (turns, _) = fx.turns_with(fx.config(limits).await).await;
        let err = turns.begin("s", &[Root::single(&session)]).await.unwrap_err();
        // A cap that had to be hit would say so.
        assert_eq!(err.code(), Code::FailedPrecondition, "{at}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_killed_git_left_is_removed() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let engine = fx.engine().await;
    engine.snap().await;
    let left = ["objects/pack/tmp_pack_x", "objects/ab/tmp_obj_y", "objects/pack/.tmp-1-pack-z.pack"].map(|name| {
        let path = engine.repo.git_dir.join(name);
        write(&engine.repo.git_dir, name, "half");
        path
    });
    // A new process, as after a kill of the host.
    let engine = fx.engine().await;
    engine.snap().await;
    assert_eq!(left.iter().filter(|path| path.exists()).collect::<Vec<&PathBuf>>(), Vec::<&PathBuf>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clean_up_that_outlived_its_host_is_waited_out() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let engine = fx.engine().await;
    engine.snap().await;
    let path = engine.repo.git_dir.join("fugue-lock");
    let lock = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path).unwrap();
    flock(&lock, FlockOperation::NonBlockingLockExclusive).unwrap();
    assert_eq!(engine.try_snap().await.unwrap_err().code(), Code::Unavailable);
    flock(&lock, FlockOperation::Unlock).unwrap();
    engine.snap().await;
}

/// A git that records, while it removes objects, whether it holds the lock itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_process_that_removes_objects_holds_the_lock() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join("git")).find(|git| git.is_file());
    let (program, seen) = (fx.temp.0.join("git"), fx.temp.0.join("seen"));
    // The lock is taken, so another open of the lock file is refused, and its standard input is
    // that file through the open one that is locked: only through it is the lock granted again.
    let held = "use Fcntl qw(:flock); my @in = stat(STDIN); my @lock = stat($ARGV[0]); \
                open(my $other, q(<), $ARGV[0]) or exit 1; exit 1 if flock($other, LOCK_EX | LOCK_NB); \
                exit(@lock && $in[0] == $lock[0] && $in[1] == $lock[1] && flock(STDIN, LOCK_EX | LOCK_NB) ? 0 : 1)";
    let body = format!(
        "case \"$*\" in\n*\\ prune\\ *) if perl -e '{held}' \"${{1#--git-dir=}}/fugue-lock\"; then echo held; else echo free; fi >>'{seen}';;\nesac\nexec '{}' \"$@\"",
        real.unwrap().display(),
        seen = seen.display(),
    );
    script(&program, &body);
    let mut config = fx.config(Limits::default()).await;
    config.git = crate::git::Availability::at(&program);
    let (turns, _) = fx.turns_with(config).await;
    turns.warm(&fx.roots()).await.unwrap();
    turns.maintain().await.unwrap();
    let held = std::fs::read_to_string(seen).unwrap();
    assert!(!held.is_empty() && held.lines().all(|line| line == "held"), "{held}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_that_changes_type_under_the_scan_is_taken_on_the_second_try() {
    let fx = Fixture::new();
    write(&fx.tree, "f", "1\n");
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join("git")).find(|git| git.is_file());
    let (program, once, file) = (fx.temp.0.join("git"), fx.temp.0.join("once"), fx.tree.join("f"));
    let body = format!(
        "case \"$*\" in\n*write-tree*) if [ ! -e '{once}' ]; then : >'{once}'; rm '{file}'; mkdir '{file}'; echo x >'{file}'/g; exit 128; fi;;\nesac\nexec '{}' \"$@\"",
        real.unwrap().display(),
        once = once.display(),
        file = file.display(),
    );
    script(&program, &body);
    let mut config = fx.config(Limits::default()).await;
    config.git = crate::git::Availability::at(&program);
    let engine = super::Engine::new(crate::store::Store::new(config), &fx.tree).await;
    // Turns hold it, so it may not be replaced: only the second try can help.
    engine.repo.holds.fetch_add(2, Ordering::Relaxed);
    let taken = engine.snap().await;
    assert_eq!(engine.paths(&taken.tree), ["f/g"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_git_did_not_take_is_counted() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    write(&fx.tree, "victim", "1\n");
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join("git")).find(|git| git.is_file());
    let program = fx.temp.0.join("git");
    // As a git that passes over a name with a warning and succeeds.
    let body = format!(
        "case \"$*\" in\n*update-index*--index-info*) tr '\\000' '\\n' | grep -v \"$(printf '\\t')victim$\" | tr '\\n' '\\000' | '{git}' \"$@\";;\n*) exec '{git}' \"$@\";;\nesac",
        git = real.unwrap().display(),
    );
    script(&program, &body);
    let mut config = fx.config(Limits::default()).await;
    config.git = crate::git::Availability::at(&program);
    let engine = super::Engine::new(crate::store::Store::new(config), &fx.tree).await;
    let taken = engine.snap().await;
    assert_eq!(engine.paths(&taken.tree), ["a"]);
    assert_eq!(taken.skipped.len(), 1);
}
