//! The bounds and the guards that no other test would miss.

#![allow(clippy::disallowed_methods)]

use futures::FutureExt as _;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::{git, host_env, script, shadow, write, Engine, Fixture};
use crate::exclude::Protected;
use crate::git::{locate, Availability, Git, Groups, LocateOptions, Target};
use crate::limits::Limits;
use crate::maintain::MaintenanceReport;
use crate::repo::refused;
use crate::safefs::Tree;
use crate::store::Store;
use crate::turns::{BaselineStatus, Root};

fn real() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join("git")).find(|git| git.is_file()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_a_turn_has_one_time_cap() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let program = fx.temp.0.join("git");
    // The scan never ends; the baselines come after it.
    script(&program, &format!("case \"$*\" in\n*diff-tree*-U0*) exec sleep 600;;\nesac\nexec '{}' \"$@\"", real().display()));
    // The bound of one command is far off: only the cap of the step ends the scan.
    let limits = Limits { turn_cap: Duration::from_secs(4), git_timeout: Duration::from_secs(3600), ..Limits::default() };
    let mut config = fx.config(limits).await;
    config.git = Availability::at(&program);
    let (turns, _) = fx.turns_with(config).await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "a", "2\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_eq!(end.metadata.files_modified, 1);
    assert!(end.scan_incomplete);
    // The cap was used up by the scan, so nothing was left for another step.
    assert_eq!(turns.baseline("s", &fx.tree.join("a")).status, BaselineStatus::None);
}

#[test]
fn a_protected_directory_that_is_not_there_yet_is_known_by_its_real_path() {
    let temp = super::Temp::new();
    std::fs::create_dir(temp.0.join("real")).unwrap();
    symlink(temp.0.join("real"), temp.0.join("link")).unwrap();
    let protected = Protected::new(&[temp.0.join("link/data/deeper")], None);
    assert!(protected.covers(&temp.0.join("real/data/deeper/f")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_directory_that_is_a_link_is_refused() {
    let fx = Fixture::new();
    let other = fx.temp.0.join("other");
    write(&other, "f", "1\n");
    write(&fx.tree, "a", "1\n");
    let engine = fx.engine().await;
    let (turns, _) = fx.turns().await;
    // Swapped after it was named, before it is used.
    std::fs::remove_dir_all(&fx.tree).unwrap();
    symlink(&other, &fx.tree).unwrap();
    assert_eq!(turns.begin("s", &fx.roots()).await.unwrap_err().code(), Code::InvalidArgument);
    assert_eq!(engine.try_snap().await.unwrap_err().code(), Code::Unavailable);

    // A directory above it that became a link leads elsewhere just as well.
    let (above, elsewhere) = (fx.temp.0.join("above"), fx.temp.0.join("elsewhere"));
    write(&above, "work/a", "1\n");
    write(&elsewhere, "work/f", "1\n");
    let engine = Engine::new(Store::new(fx.config(Limits::default()).await), &above.join("work")).await;
    std::fs::remove_dir_all(&above).unwrap();
    symlink(&elsewhere, &above).unwrap();
    assert_eq!(engine.try_snap().await.unwrap_err().code(), Code::Unavailable);
}

fn modes(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let meta = entry.metadata().unwrap();
        if meta.mode() & 0o077 != 0 {
            out.push(entry.path());
        }
        if meta.is_dir() {
            modes(&entry.path(), out);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_can_read_a_shadow_repository() {
    let fx = Fixture::new();
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, "a", "1\n");
    git(&fx.tree, &["add", "a"]);
    let (turns, _) = fx.turns().await;
    for n in 0..300 {
        write(&fx.tree, &format!("many/{n}"), format!("{n}\n"));
    }
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "a", "2\n");
    turns.end("s", "t", Some(&id)).await;
    turns.maintain().await.unwrap();
    let dir = shadow(&fx.data, &fx.tree);
    assert_eq!(std::fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
    let mut open = Vec::new();
    modes(&dir, &mut open);
    assert_eq!(open, Vec::<PathBuf>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn git_is_given_no_variable_of_the_host() {
    let fx = Fixture::new();
    let (program, seen) = (fx.temp.0.join("git"), fx.temp.0.join("seen"));
    script(&program, &format!("env >'{}'", seen.display()));
    let git = Git {
        program,
        path: std::env::var_os("PATH").unwrap(),
        no_home: fx.temp.0.join("none"),
        excludes: "/dev/null".into(),
        attributes: "/dev/null".into(),
        timeout: Duration::from_secs(10),
        held: None,
        groups: Groups::default(),
    };
    // Cargo sets its variables for the test process.
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    git.run(Target { git_dir: &fx.data, work_tree: None, lease: None }, "version", &[], None, 1024).await.unwrap();
    let seen = std::fs::read_to_string(seen).unwrap();
    assert!(!seen.contains("CARGO"), "{seen}");
    assert!(seen.contains(&format!("HOME={}", fx.temp.0.join("none").display())), "{seen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_git_of_a_relative_path_entry_is_not_taken() {
    let temp = super::Temp::new();
    script(&temp.0.join("git"), "echo 'git version 2.40.0'");
    // The same directory, named from the one the test runs in.
    let up: PathBuf = std::env::current_dir().unwrap().components().skip(1).map(|_| "..").collect();
    let relative = up.join(temp.0.strip_prefix("/").unwrap());
    assert!(relative.join("git").is_file());
    let mut env = host_env(&temp.0);
    env.path = relative.into();
    let options = LocateOptions { macos: false, dirs: Vec::new(), ..LocateOptions::default() };
    assert_eq!(locate(&options, &env).await.path, None);
}

/// A direct spawn on macOS would give this file to the shell, which would answer as a git does.
#[tokio::test(flavor = "multi_thread")]
async fn a_git_that_is_no_program_is_not_run() {
    let temp = super::Temp::new();
    let git = temp.0.join("git");
    script(&git, "");
    std::fs::write(&git, "echo 'git version 2.40.0'\n").unwrap();
    let mut env = host_env(&temp.0);
    env.path = temp.0.clone().into();
    let options = LocateOptions { macos: false, dirs: Vec::new(), ..LocateOptions::default() };
    assert_eq!(locate(&options, &env).await.path, None);
}

#[tokio::test(flavor = "current_thread")]
async fn a_dropped_command_keeps_the_repository_until_its_process_is_reaped() {
    let fx = Fixture::new();
    let engine = fx.engine().await;
    let lease = engine.repo.lock().await.unwrap();
    let mut command = tokio::process::Command::new("/bin/sleep");
    command.arg("600");
    let running = engine.context.git.start(command, "sleep", false, Some(&lease)).unwrap();
    let id = running.id().unwrap();
    drop(lease);
    drop(running);
    // Nothing has run since the drop, so the process is not reaped yet.
    let gate = engine.repo.gate();
    assert!(gate.try_lock().is_err());
    drop(gate.lock().await);
    assert!(!Path::new(&format!("/proc/{id}")).exists() || !cfg!(target_os = "linux"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_scan_stops() {
    let fx = Fixture::new();
    let tree = Tree::open(&fx.tree).unwrap();
    let cancel = AtomicBool::new(true);
    let bounds = crate::walk::Bounds { entries: 10, depth: 2, repositories: 2, refuse_special: true };
    write(&fx.tree, "a", "1\n");
    let found = crate::walk::walk(&tree, &fx.tree, &|_| false, bounds, &cancel);
    assert_eq!(found.err().map(|err| err.code()), Some(Code::Unavailable));
    let raw = b"? a\0";
    let (limits, protected, none) = (Limits::default(), Protected::default(), Default::default());
    let scanner = crate::repo::Scanner {
        tree: &tree,
        work_tree: &fx.tree,
        limits: &limits,
        protected: &protected,
        tracked: &none,
        ignored: &none,
        below: &[],
        open: &none,
        cancel: &cancel,
    };
    assert_eq!(scanner.plan(&crate::repo::listing(raw)).err().map(|err| err.code()), Some(Code::Unavailable));
}

/// Where the file system folds case, `.git` opens a `.GIT` too. A hard link gives one file both
/// names here, so the question has that answer without such a file system. One that folds case
/// refuses the link, so not on macOS.
#[cfg(target_os = "linux")]
#[test]
fn a_dot_git_is_told_by_the_file_system() {
    use std::ffi::CStr;
    use std::os::fd::AsFd;

    let temp = super::Temp::new();
    for dir in ["folding", "other", "both"] {
        write(&temp.0.join(dir), ".GIT", "");
    }
    std::fs::hard_link(temp.0.join("folding/.GIT"), temp.0.join("folding/.git")).unwrap();
    write(&temp.0.join("both"), ".git", "");
    let tree = Tree::open(&temp.0).unwrap();
    let is = |dir: &str, name: &CStr| crate::walk::is_dot_git(tree.open_dir(dir.as_bytes()).unwrap().as_fd(), name);
    assert!(is("folding", c".GIT") && is("folding", c".git") && is("both", c".git"));
    assert!(!is("other", c".GIT") && !is("both", c".GIT") && !is("both", c".gitx"));
}

/// Where case counts, git reads inside a `.GIT` as inside any directory, so the walk goes there
/// and refuses what would hold git.
#[tokio::test(flavor = "multi_thread")]
async fn a_fifo_that_git_reads_in_a_directory_of_another_case_is_refused() {
    let fx = Fixture::new();
    write(&fx.tree, "sub/.GIT/x", "1\n");
    let fifo = fx.tree.join("sub/.GIT/.gitignore");
    assert!(std::process::Command::new("mkfifo").arg(fifo).status().unwrap().success());
    let tree = Tree::open(&fx.tree).unwrap();
    let bounds = crate::walk::Bounds { entries: 10, depth: 3, repositories: 2, refuse_special: true };
    let found = crate::walk::walk(&tree, &fx.tree, &|_| false, bounds, &AtomicBool::new(false));
    // A file system that folds case takes it for the repository's own, which is not walked.
    assert_eq!(found.is_err(), !fx.tree.join("sub/.git").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_ceiling_counts_the_files_already_recorded() {
    let fx = Fixture::new();
    for name in ["a", "b", "c"] {
        write(&fx.tree, name, "1\n");
    }
    let engine = fx.engine_with(Limits { max_files: 3, ..Limits::default() }).await;
    engine.snap().await;
    write(&fx.tree, "d", "1\n");
    assert_eq!(engine.try_snap().await.unwrap_err().code(), Code::FailedPrecondition);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checkpoint_id_cannot_leave_the_refs() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let engine = fx.engine().await;
    let taken = engine.snap().await;
    for id in ["..", "../../x", "a/b", "", &"a".repeat(65)] {
        let err = engine.repo.write_ref(id, crate::repo::Slot::Before, &taken.tree).unwrap_err();
        assert_eq!(err.code(), Code::InvalidArgument, "{id}");
        assert!(engine.repo.drop_checkpoint(id).is_err(), "{id}");
    }
}

#[test]
fn the_names_git_refuses() {
    for name in [".git", "a/.GIT/x", "git~1/x", ".git./x", ".git /x", ".git::$INDEX_ALLOCATION/x", "a\\.git\\x", ".g\u{200c}it/x"] {
        assert!(refused(name.as_bytes(), false), "{name}");
    }
    for name in [".gitignore", ".github/x", "a.git", "git~12x", ".gitmodules"] {
        assert!(!refused(name.as_bytes(), false), "{name}");
    }
    assert!(refused(b"a/.gitmodules", true) && refused(b"GITMOD~1", true) && !refused(b"gitmodules", true));
}

#[tokio::test(flavor = "multi_thread")]
async fn maintenance_packs_only_what_changed_and_packs_before_it_removes() {
    let fx = Fixture::new();
    write(&fx.tree, "big", "0".repeat(1 << 20));
    let limits = Limits { max_project_bytes: 300 << 10, ..Limits::default() };
    let (turns, _) = fx.turns_with(fx.config(limits).await).await;
    turns.warm(&[Root::single(&fx.tree)]).await.unwrap();
    let key = shadow(&fx.data, &fx.tree).file_name().unwrap().to_str().unwrap().to_owned();
    let report = turns.maintain().await.unwrap();
    assert_eq!((report.removed, report.packed), (Vec::new(), vec![key]), "over the ceiling only while loose");
    let report = turns.maintain().await.unwrap();
    assert_eq!((report.removed.len(), report.packed.len()), (0, 0), "nothing changed");
}

/// With the one thread for blocking work taken, a clean-up that has nothing to run cannot get past
/// reading the disk.
#[test]
fn maintenance_reads_the_disk_off_the_async_workers() {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().max_blocking_threads(1).build().unwrap();
    runtime.block_on(async {
        let fx = Fixture::new();
        write(&fx.tree, "a", "1\n");
        let (turns, _) = fx.turns().await;
        turns.warm(&[Root::single(&fx.tree)]).await.unwrap();
        turns.maintain().await.unwrap();
        let context = turns.store.context(&[]).await.unwrap();
        let dir = shadow(&fx.data, &fx.tree);
        let key = dir.file_name().unwrap().to_str().unwrap().to_owned();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let busy = tokio::task::spawn_blocking(move || held.recv());
        let mut report = MaintenanceReport::default();
        assert!(turns.maintain_one(&context, key, &dir, &mut report).now_or_never().is_none());
        drop(release);
        busy.await.unwrap().unwrap_err();
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shadow_that_stays_over_its_ceiling_is_kept_and_reported() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let limits = Limits { max_project_bytes: 1, ..Limits::default() };
    let engine = Engine::new(Store::new(fx.config(limits.clone()).await), &fx.tree).await;
    engine.snap().await;
    let (turns, _) = fx.turns_with(fx.config(limits).await).await;
    // A new one would be as large: nothing is rebuilt and nothing packed again.
    for packed in [1, 0] {
        let report = turns.maintain().await.unwrap();
        assert_eq!((report.removed.len(), report.packed.len(), report.oversized.len()), (0, packed, 1));
    }
}
