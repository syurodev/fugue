//! Files that cannot or must not be read, locks a killed git left, the caps with a real stop of the
//! child processes, and finding a git.

#![allow(clippy::disallowed_methods)]

use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_transcript::{TURN_DIFF_PARTIAL, TURN_DIFF_UNAVAILABLE};

use super::{chmod, host_env, named, script, write, Fixture, Temp};
use crate::git::{locate, Availability, LocateOptions};
use crate::limits::{Limits, SkipReason};
use crate::store::{Config, Store};
use crate::turns::Root;

/// The longest a signal that must come is waited for.
const SIGNAL: Duration = Duration::from_secs(30);

fn mkfifo(path: &Path) {
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
}

fn skipped(captured: &crate::repo::Captured) -> Vec<(String, &'static str)> {
    let mut out: Vec<_> = captured.skipped.iter().map(|s| (String::from_utf8_lossy(&s.path).into_owned(), s.reason.as_str())).collect();
    out.sort();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fifo_in_place_of_a_file_neither_blocks_nor_fails_the_snapshot() {
    let fx = Fixture::new();
    write(&fx.tree, "pipe", "was a file\n");
    write(&fx.tree, "other", "o\n");
    let engine = fx.engine().await;
    let first = engine.snap().await;
    std::fs::remove_file(fx.tree.join("pipe")).unwrap();
    mkfifo(&fx.tree.join("pipe"));
    mkfifo(&fx.tree.join("new-pipe"));
    let second = tokio::time::timeout(SIGNAL, engine.try_snap()).await.unwrap().unwrap();
    assert_eq!(engine.paths(&second.tree), ["other"]);
    assert_eq!(named(&engine.diff(&first.tree, &second.tree).await), [("pipe".to_owned(), "deleted")]);
}

/// The scanner looks before it reads; these are the reads of a file that changed in between.
#[test]
fn reading_follows_no_link_and_never_blocks() {
    let temp = Temp::new();
    let (tree, outside) = (temp.0.join("tree"), temp.0.join("outside"));
    write(&outside, "f", "o\n");
    write(&tree, "d/f", "i\n");
    std::os::unix::fs::symlink(&outside, tree.join("linked")).unwrap();
    std::os::unix::fs::symlink(outside.join("f"), tree.join("link")).unwrap();
    mkfifo(&tree.join("pipe"));
    let (done, opened) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let tree = crate::safefs::Tree::open(&tree).unwrap();
        assert_eq!(tree.read(b"d/f", 10).unwrap(), b"i\n");
        let refused: Vec<bool> =
            [&b"linked/f"[..], b"link", b"pipe", b"d", b"d/../d/f", b"../outside/f"].iter().map(|p| tree.read(p, 10).is_err()).collect();
        assert!(tree.readlink(b"linked/f").is_err());
        done.send(refused).unwrap();
    });
    assert_eq!(opened.recv_timeout(SIGNAL).unwrap(), [true; 6]);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_read_is_left_as_it_was_and_named() {
    if rustix::process::getuid().is_root() {
        return;
    }
    let fx = Fixture::new();
    write(&fx.tree, "locked", "before\n");
    write(&fx.tree, "dir/inside", "i\n");
    let engine = fx.engine().await;
    let first = engine.snap().await;
    write(&fx.tree, "locked", "after, and longer\n");
    chmod(&fx.tree.join("locked"), 0o000);
    write(&fx.tree, "new-locked", "n\n");
    chmod(&fx.tree.join("new-locked"), 0o000);
    let second = engine.try_snap().await;
    // The same in a snapshot of many new files.
    for n in 0..300 {
        write(&fx.tree, &format!("many/{n}"), "m\n");
    }
    let third = engine.try_snap().await;
    chmod(&fx.tree.join("locked"), 0o600);
    chmod(&fx.tree.join("new-locked"), 0o600);
    let (second, third) = (second.unwrap(), third.unwrap());
    let unreadable = [("locked".to_owned(), "unreadable"), ("new-locked".to_owned(), "unreadable")];
    assert_eq!(skipped(&second), unreadable);
    assert_eq!(skipped(&third), unreadable);
    assert!(engine.diff(&first.tree, &second.tree).await.is_empty(), "an unreadable file is not a deleted one");
    assert_eq!(engine.diff(&second.tree, &third.tree).await.len(), 300);
}

#[tokio::test(flavor = "multi_thread")]
async fn locks_a_killed_git_left_do_not_stop_later_snapshots() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let engine = fx.engine().await;
    engine.snap().await;
    for lock in ["index.lock", "packed-refs.lock", "config.lock", "refs/fugue/import-tmp.lock"] {
        let path = engine.repo.git_dir.join(lock);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    for n in 0..300 {
        write(&fx.tree, &format!("many/{n}"), "m\n");
    }
    assert_eq!(engine.paths(&engine.snap().await.tree).len(), 301);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tracked_file_that_grows_past_the_cap_leaves_the_tree_in_a_large_snapshot_too() {
    let fx = Fixture::new();
    write(&fx.tree, "data", "small\n");
    let engine = fx.engine_with(Limits { max_file_bytes: 64, ..Limits::default() }).await;
    engine.snap().await;
    write(&fx.tree, "data", "x".repeat(65));
    for n in 0..300 {
        write(&fx.tree, &format!("many/{n}"), "m\n");
    }
    write(&fx.tree, "many/big", "y".repeat(65));
    let taken = engine.snap().await;
    assert_eq!(engine.paths(&taken.tree).len(), 300);
    let reasons: Vec<_> = taken.skipped.iter().map(|s| (s.reason, s.bytes)).collect();
    assert_eq!(reasons, [(SkipReason::TooLarge, 65), (SkipReason::TooLarge, 65)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_over_the_file_ceiling_is_refused() {
    let fx = Fixture::new();
    for n in 0..5 {
        write(&fx.tree, &format!("f{n}"), "x\n");
    }
    let engine = fx.engine_with(Limits { max_files: 4, ..Limits::default() }).await;
    assert_eq!(engine.try_snap().await.unwrap_err().code(), Code::FailedPrecondition);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_names_no_content_and_an_unavailable_git_gives_none() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "CONTENT\n");
    let mut config = fx.config(Limits::default()).await;
    config.git = Availability { reason: "git was not found on PATH".to_owned(), ..Availability::default() };
    let (turns, _) = fx.turns_with(config).await;
    let err = turns.begin("s", &fx.roots()).await.unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    assert!(!format!("{err:?} {err}").contains("CONTENT"));
    assert_eq!(turns.end("s", "t", None).await.metadata.status, TURN_DIFF_UNAVAILABLE);
}

/// A git that stops at `ls-files` for a work tree whose path holds `slow`, with a child of its own,
/// and everything else is the real one. Both hold the write end of `alive`: it reads to its end
/// only when neither is left.
struct StuckGit {
    program: PathBuf,
    alive: PathBuf,
    pids: PathBuf,
}

fn stuck_git(temp: &Temp) -> StuckGit {
    let (program, alive, never, pids) = (temp.0.join("git"), temp.0.join("alive"), temp.0.join("never"), temp.0.join("pids"));
    mkfifo(&alive);
    mkfifo(&never);
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join("git")).find(|git| git.is_file());
    let body = format!(
        "case \"$(pwd -P) $*\" in\n*/slow\\ *ls-files*) ;;\n*) exec '{}' \"$@\" ;;\nesac\nexec 3>'{}'\ncat '{}' &\necho $$ $! > '{}'\necho started >&3\nwait",
        real.unwrap().display(),
        alive.display(),
        never.display(),
        pids.display(),
    );
    script(&program, &body);
    StuckGit { program, alive, pids }
}

/// Signals when the stuck git runs, and again when it and its child are gone.
struct Watch {
    started: tokio::sync::oneshot::Receiver<()>,
    gone: tokio::sync::oneshot::Receiver<()>,
    pids: PathBuf,
}

impl StuckGit {
    fn watch(&self) -> Watch {
        let (alive, pids) = (self.alive.clone(), self.pids.clone());
        let (started_in, started) = tokio::sync::oneshot::channel();
        let (gone_in, gone) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(std::fs::File::open(alive).unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let _ = started_in.send(());
            let mut rest = Vec::new();
            reader.read_to_end(&mut rest).unwrap();
            let _ = gone_in.send(());
        });
        Watch { started, gone, pids }
    }
}

impl Watch {
    async fn gone(self) {
        if tokio::time::timeout(SIGNAL, self.gone).await.is_err() {
            // Only the two processes this test started, so a failing run leaves nothing.
            let pids = std::fs::read_to_string(&self.pids).unwrap_or_default();
            let _ = Command::new("kill").arg("-KILL").args(pids.split_whitespace()).status();
            panic!("a git process was left running");
        }
    }
}

async fn stuck_config(fx: &Fixture, git: &StuckGit, limits: Limits) -> Config {
    let mut config = fx.config(limits).await;
    config.git = Availability::at(&git.program);
    config
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cap_that_is_hit_stops_git_and_its_children_and_gives_no_diff() {
    let fx = Fixture::new();
    let slow = fx.temp.0.join("slow");
    write(&slow, "a", "1\n");
    write(&fx.tree, "a", "1\n");
    let git = stuck_git(&fx.temp);
    // Left alone takes git to be stuck for half the cap: the rest is for a loaded machine to get there.
    let limits = Limits { turn_cap: Duration::from_secs(8), ..Limits::default() };
    let (turns, clock) = fx.turns_with(stuck_config(&fx, &git, limits).await).await;

    let watch = git.watch();
    let err = turns.begin("s", &[Root::single(&slow)]).await.unwrap_err();
    assert_eq!(err.code(), Code::DeadlineExceeded);
    watch.gone().await;
    assert_eq!(turns.held(), 0);

    // Left alone for a while: the next send does not pay the cap again.
    let err = turns.begin("s", &[Root::single(&slow)]).await.unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    clock.advance(Duration::from_secs(61));

    // With another directory in the call, that one is recorded and the turn says partial.
    let watch = git.watch();
    let roots = [Root { label: "ok".into(), path: fx.tree.clone() }, Root { label: "slow".into(), path: slow.clone() }];
    let id = turns.begin("s", &roots).await.unwrap();
    watch.gone().await;
    write(&fx.tree, "a", "2\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
    assert_eq!(end.content.map(|c| (c.files.len(), c.skipped)), Some((1, 1)));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_bound_of_one_command_stops_it() {
    let fx = Fixture::new();
    let slow = fx.temp.0.join("slow");
    write(&slow, "a", "1\n");
    let git = stuck_git(&fx.temp);
    let limits = Limits { git_timeout: Duration::from_secs(3), ..Limits::default() };
    let engine = super::Engine::new(Store::new(stuck_config(&fx, &git, limits).await), &slow).await;
    let watch = git.watch();
    assert_eq!(engine.try_snap().await.unwrap_err().code(), Code::DeadlineExceeded);
    watch.gone().await;
    // The repository is free again once the process is reaped.
    tokio::time::timeout(SIGNAL, engine.repo.lock()).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_caller_that_stops_waiting_leaves_no_process() {
    let fx = Fixture::new();
    let slow = fx.temp.0.join("slow");
    write(&slow, "a", "1\n");
    let git = stuck_git(&fx.temp);
    let (turns, _) = fx.turns_with(stuck_config(&fx, &git, Limits::default()).await).await;
    let turns = std::sync::Arc::new(turns);
    let mut watch = git.watch();
    let call = {
        let (turns, slow) = (std::sync::Arc::clone(&turns), slow.clone());
        tokio::spawn(async move { turns.begin("s", &[Root::single(slow)]).await })
    };
    tokio::time::timeout(SIGNAL, &mut watch.started).await.unwrap().unwrap();
    call.abort();
    watch.gone().await;
    assert_eq!(turns.held(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_git_that_is_too_old_is_not_used() {
    let temp = Temp::new();
    let dir = temp.0.join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    script(&dir.join("git"), "echo 'git version 2.25.9'");
    let options = LocateOptions { macos: false, dirs: vec![dir.clone()], ..LocateOptions::default() };
    let mut env = host_env(&temp.0);
    env.path = dir.clone().into_os_string();
    let found = locate(&options, &env).await;
    assert_eq!((found.path, found.reason.as_str()), (None, "git 2.25.9 is older than the required 2.26"));
    script(&dir.join("git"), "echo 'git version 2.39.5 (Apple Git-154)'");
    let found = locate(&options, &env).await;
    assert_eq!((found.path, found.version.as_str()), (Some(dir.join("git")), "2.39.5"));
    // The stub macOS ships is not run without the command line tools.
    let shim = LocateOptions { macos: true, shim: dir.join("git"), toolchains: Vec::new(), dirs: Vec::new() };
    assert!(locate(&shim, &env).await.reason.contains("Command Line Tools"));
}
