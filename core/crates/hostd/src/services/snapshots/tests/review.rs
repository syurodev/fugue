//! The priming, the clean-up, the directories that do not answer and the places no turn records.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::ffi::OsString;
use std::future::Future;
use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use fugue_platform::clock::FakeClock;
use fugue_snapshot::BaselineStatus;
use futures::FutureExt as _;

use super::super::{credentials, host, FIRST_CLEAN_UP};
use super::{git, write, Host, SESSION, TURN_CAP};
use crate::config::{Config, ENV_DATA_DIR, ENV_RUNTIME_DIR};
use crate::services::vendor::TurnSnapshots;

/// A git that says it got to the listing of a directory named `name` and then does not answer.
fn hanging_git(dir: &Path, name: &str) -> (PathBuf, std::fs::File) {
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join("git")).find(|git| git.is_file()).unwrap();
    let entered = dir.join("entered");
    assert!(std::process::Command::new("mkfifo").arg(&entered).status().unwrap().success());
    // Open both ways: no writer waits for a reader, and the reader never meets an end.
    let lines = std::fs::OpenOptions::new().read(true).write(true).open(&entered).unwrap();
    let body = format!(
        "#!/bin/sh\ncase \"$(pwd -P) $*\" in\n*/{name}\\ *ls-files*) echo >>'{}'; exec sleep 30 ;;\nesac\nexec '{}' \"$@\"\n",
        entered.display(),
        real.display()
    );
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // Another process writes it: a file this one had open for writing may not be run.
    let script = "printf '%s' \"$2\" >\"$1\" && chmod 755 \"$1\"";
    let wrote = std::process::Command::new("sh").args(["-c", script, "sh"]).arg(bin.join("git")).arg(body).status().unwrap();
    assert!(wrote.success());
    (bin, lines)
}

/// Waits until the git that does not answer was reached, or fails after a long while.
async fn entered(lines: std::fs::File) {
    let (got, wait) = std::sync::mpsc::channel();
    // A thread of its own: a read that is never answered must not hold up the end of the test.
    std::thread::spawn(move || {
        let read = std::io::BufReader::new(lines).read_line(&mut String::new());
        got.send(read.is_ok()).ok();
    });
    let told = tokio::task::spawn_blocking(move || wait.recv_timeout(Duration::from_secs(20)));
    assert!(matches!(told.await, Ok(Ok(true))), "git was not reached");
}

/// A host whose git hangs in the directory `name`.
async fn hanging(name: &'static str, turn_cap: Duration) -> (Host, std::fs::File) {
    let mut lines = None;
    let host = Host::with(|dir, setup| {
        let (bin, seen) = hanging_git(dir, name);
        let path = std::iter::once(bin).chain(std::env::split_paths(&setup.env.path));
        setup.env.path = std::env::join_paths(path).unwrap();
        setup.turn_cap = turn_cap;
        lines = Some(seen);
    })
    .await;
    (host, lines.unwrap())
}

#[tokio::test]
async fn a_session_is_primed_when_it_attaches() {
    let host = Host::start().await;
    let repo = host.dir.join("repo");
    write(&repo.join("a.txt"), "one\n");
    host.snapshots.attach(SESSION, &repo);
    let task = host.snapshots.warming().remove(SESSION);
    task.unwrap().wait().await.unwrap();
    assert!(host.stored("one\n"));
}

#[tokio::test]
async fn a_session_that_ends_stops_its_priming() {
    let (host, lines) = hanging("repo", TURN_CAP).await;
    let repo = host.dir.join("repo");
    write(&repo.join("a.txt"), "one\n");
    host.snapshots.attach(SESSION, &repo);
    entered(lines).await;
    // The clean-up and the priming.
    assert_eq!(host.snapshots.supervisor.running(), 2);
    host.snapshots.release(SESSION);
    let stopped = async {
        while host.snapshots.supervisor.running() > 1 {
            tokio::task::yield_now().await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(5), stopped).await.is_ok(), "the priming goes on");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_does_not_answer_costs_a_turn_the_priming_wait_only() {
    let cap = Duration::from_secs(4);
    let (host, lines) = hanging("stuck", cap).await;
    let repo = host.dir.join("repo");
    write(&repo.join("a.txt"), "one\n");
    write(&repo.join("stuck/b.txt"), "one\n");
    git(&repo.join("stuck"), &["init", "-q"]);
    host.snapshots.attach(SESSION, &repo);
    entered(lines).await;
    let started = Instant::now();
    let baseline = host.snapshots.begin(SESSION, &repo).await;
    assert!(started.elapsed() < cap * 3 / 4, "{:?}", started.elapsed());
    assert!(baseline.is_some(), "the directory that answers was lost too");
    host.snapshots.track(SESSION, "t-1", &repo);
    write(&repo.join("a.txt"), "two\n");
    let ended = host.snapshots.end(SESSION, "t-1", baseline).await;
    assert_eq!((ended.metadata.status.as_str(), Host::listed(&ended)), ("partial", vec!["a.txt".to_owned()]));
    host.snapshots.release(SESSION);
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn the_clean_up_runs_by_itself() {
    let clock = Arc::new(FakeClock::new(SystemTime::now()));
    let time = Arc::clone(&clock);
    let host = Host::with(move |_, setup| setup.clock = time).await;
    let repo = host.dir.join("repo");
    assert!(host.snapshots.begin(SESSION, &repo).await.is_some());
    assert_eq!(host.snapshots.turns.held(), 1);
    clock.advance(Duration::from_secs(31 * 24 * 60 * 60));
    // Nothing but the timer is left to run it; a snapshot past the retention goes first.
    tokio::time::pause();
    tokio::time::advance(FIRST_CLEAN_UP + Duration::from_secs(1)).await;
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
    assert_eq!(host.snapshots.turns.held(), 0, "no clean-up ran");
    tokio::time::resume();
}

#[tokio::test]
async fn a_session_among_the_configuration_records_no_credential() {
    let host = Host::start().await;
    let config = host.dir.join("home/.config");
    let secrets = ["gcloud/credentials.db", "gh/hosts.yml", "git/credentials", "op/config", "google-chrome/Default/Login Data"];
    for name in secrets {
        write(&config.join(name), "SECRET before\n");
    }
    write(&config.join("nvim/init.lua"), "one\n");
    let ended = host
        .turn("t-1", &config, || {
            for name in secrets {
                write(&config.join(name), "SECRET after\n");
            }
            write(&config.join("nvim/init.lua"), "two\n");
        })
        .await;
    assert_eq!(Host::listed(&ended), ["nvim/init.lua"]);
    assert!(!host.stored("SECRET before\n") && !host.stored("SECRET after\n"));
    for name in secrets {
        assert_eq!(host.snapshots.baseline(SESSION, &config.join(name)).status, BaselineStatus::None, "{name}");
    }
    let keys = host.dir.join("home/.gnupg");
    write(&keys.join("secring.gpg"), "SECRET ring\n");
    assert!(host.snapshots.begin(SESSION, &keys).await.is_none());
}

#[tokio::test]
async fn the_places_a_variable_names_and_the_hosts_own_are_not_recorded() {
    let host = Host::with(|dir, setup| {
        setup.vars = vec![("CLAUDE_CONFIG_DIR".into(), dir.join("repo/claude").into_os_string())];
        setup.private_dirs = vec![dir.join("run")];
    })
    .await;
    let repo = host.dir.join("repo");
    let kept = ["claude/.credentials.json", "claude/projects/p/talk.jsonl"];
    for name in kept {
        write(&repo.join(name), "SECRET before\n");
    }
    write(&repo.join("a.txt"), "one\n");
    let ended = host
        .turn("t-1", &repo, || {
            for name in kept {
                write(&repo.join(name), "SECRET after\n");
            }
            write(&repo.join("a.txt"), "two\n");
        })
        .await;
    assert_eq!(Host::listed(&ended), ["a.txt"]);
    assert!(!host.stored("SECRET before\n") && !host.stored("SECRET after\n"));
    let run = host.dir.join("run");
    write(&run.join("f"), "1\n");
    assert!(host.snapshots.begin(SESSION, &run).await.is_none());
}

#[tokio::test]
async fn a_relative_credential_directory_is_kept_out_of_the_directory_of_the_session() {
    let host = Host::with(|_, setup| {
        setup.vars = [("GH_CONFIG_DIR", "creds"), ("CODEX_HOME", "."), ("XDG_CONFIG_HOME", "conf"), ("GNUPGHOME", "")]
            .map(|(name, value)| (name.into(), value.into()))
            .to_vec();
    })
    .await;
    let repo = host.dir.join("repo");
    let kept = ["creds/hosts.yml", "auth.json", "conf/gh/hosts.yml"];
    for name in kept {
        write(&repo.join(name), "SECRET before\n");
    }
    write(&repo.join("a.txt"), "one\n");
    let ended = host
        .turn("t-1", &repo, || {
            for name in kept {
                write(&repo.join(name), "SECRET after\n");
            }
            write(&repo.join("a.txt"), "two\n");
        })
        .await;
    assert_eq!(Host::listed(&ended), ["a.txt"]);
    assert!(!host.stored("SECRET before\n") && !host.stored("SECRET after\n"));
}

#[tokio::test]
async fn a_credential_directory_that_resolves_to_the_home_keeps_out_its_files_only() {
    for written in ["home/../home", "alias"] {
        let host = Host::with(|dir, setup| {
            std::os::unix::fs::symlink(dir.join("home"), dir.join("alias")).unwrap();
            setup.vars = vec![("CODEX_HOME".into(), dir.join(written).into_os_string())];
        })
        .await;
        let home = host.dir.join("home");
        write(&home.join("auth.json"), "SECRET before\n");
        write(&home.join("project/a.txt"), "one\n");
        let ended = host
            .turn("t-1", &home, || {
                write(&home.join("auth.json"), "SECRET after\n");
                write(&home.join("project/a.txt"), "two\n");
            })
            .await;
        assert_eq!(Host::listed(&ended), ["project/a.txt"], "{written}");
        assert!(!host.stored("SECRET before\n") && !host.stored("SECRET after\n"), "{written}");
    }
}

#[test]
fn a_variable_moves_the_places_that_are_protected() {
    let vars = |pairs: &[(&str, &str)]| -> Vec<(OsString, OsString)> {
        pairs.iter().map(|(name, value)| (OsString::from(name), OsString::from(value))).collect()
    };
    let named = [
        ("CLAUDE_CONFIG_DIR", "/a/claude"),
        ("CODEX_HOME", "/a/codex"),
        ("CLOUDSDK_CONFIG", "/a/gcloud"),
        ("GH_CONFIG_DIR", "/a/gh"),
        ("GNUPGHOME", "/a/gnupg"),
    ];
    let places = credentials::places(Some(Path::new("/h")), &vars(&named));
    for (_, dir) in named {
        assert!(places.contains(&PathBuf::from(dir)), "{dir}");
    }
    // The configuration directory keeps what else it holds.
    let places = credentials::places(None, &vars(&[("XDG_CONFIG_HOME", "/x")]));
    assert!(places.contains(&PathBuf::from("/x/gcloud")) && !places.contains(&PathBuf::from("/x")));
    // One that holds the home would take every session with it.
    let places = credentials::places(Some(Path::new("/h/me")), &vars(&[("CLAUDE_CONFIG_DIR", "/h/me")]));
    assert!(places.contains(&PathBuf::from("/h/me/.credentials.json")) && !places.contains(&PathBuf::from("/h/me")));
}

#[tokio::test]
async fn the_running_host_keeps_out_its_own_directories_and_hears_its_environment() {
    let host = Host::start().await;
    let env = HashMap::from([(ENV_DATA_DIR, "/d"), (ENV_RUNTIME_DIR, "/run/u")]);
    let cfg = Config::from_env(|key| env.get(key).map(Into::into)).unwrap();
    let built = host::setup(&cfg, Path::new("/d"), Path::new("/s/fugue.sock"), &host.snapshots.logger, &host.state).unwrap();
    let own = ["/run/u/fugue", "/s"].iter().all(|dir| built.private_dirs.contains(&PathBuf::from(dir)));
    // The environment is not printed: it can hold secrets.
    assert!(own && built.vars == std::env::vars_os().collect::<Vec<_>>(), "{:?}", built.private_dirs);
}

#[test]
fn histories_and_the_secrets_of_tools_are_on_the_list() {
    let places = credentials::places(Some(Path::new("/h")), &[]);
    let names = [
        ".codex/sessions",
        ".codex/history.jsonl",
        ".claude/history.jsonl",
        ".config/rclone",
        ".config/containers/auth.json",
        ".config/sops/age",
        ".terraform.d/credentials.tfrc.json",
        ".m2/settings.xml",
        ".gradle/gradle.properties",
    ];
    for name in names {
        assert!(places.contains(&Path::new("/h").join(name)), "{name}");
    }
    // A variable that names the home keeps the same files of it out.
    let vars = [("CLAUDE_CONFIG_DIR", "/m"), ("CODEX_HOME", "/m")].map(|(name, value)| (name.into(), value.into()));
    let places = credentials::places(Some(Path::new("/m")), &vars);
    for name in ["history.jsonl", "sessions"] {
        assert!(places.contains(&Path::new("/m").join(name)), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_directory_that_is_left_alone_does_not_lose_the_repositories_inside_it() {
    let (host, _lines) = hanging("repo", Duration::from_secs(2)).await;
    let repo = host.dir.join("repo");
    write(&repo.join("a.txt"), "one\n");
    write(&repo.join("inner/b.txt"), "one\n");
    git(&repo.join("inner"), &["init", "-q"]);
    // The first turn waits out the cap; the next ones leave the slow directory out at once.
    for turn in ["t-0", "t-1", "t-2"] {
        let ended = host.turn(turn, &repo, || write(&repo.join("inner/b.txt"), &format!("{turn}\n"))).await;
        let seen = (ended.metadata.status.as_str(), Host::listed(&ended));
        assert_eq!(seen, ("partial", vec!["inner/b.txt".to_owned()]), "{turn}");
    }
}

/// `what`, or a failure after a long real time: under a paused clock no timer of the runtime ends
/// a wait that should have ended.
async fn in_time<T>(what: impl Future<Output = T>) -> T {
    let (done, waiting) = std::sync::mpsc::channel::<()>();
    let late = tokio::task::spawn_blocking(move || waiting.recv_timeout(Duration::from_secs(20)));
    tokio::select! {
        biased;
        out = what => {
            drop(done);
            out
        }
        _ = late => panic!("the wait did not end"),
    }
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn the_search_and_the_snapshot_of_a_start_share_one_deadline() {
    let (host, lines) = hanging("repo", TURN_CAP).await;
    let repo = host.dir.join("repo");
    write(&repo.join("a.txt"), "one\n");
    // While a blocking task is at work only the test moves the clock.
    tokio::time::pause();
    let (hold, held) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || held.recv());
    let mut begin = host.snapshots.begin(SESSION, &repo);
    assert!((&mut begin).now_or_never().is_none());
    // A quarter of the cap goes before the snapshot begins.
    tokio::time::advance(TURN_CAP / 4).await;
    tokio::select! {
        biased;
        _ = &mut begin => panic!("the start did not wait for git"),
        () = entered(lines) => {}
    }
    tokio::time::advance(TURN_CAP / 4 * 3 + Duration::from_millis(2)).await;
    assert!(in_time(begin).await.is_none());
    drop(hold);
    tokio::time::resume();
}
