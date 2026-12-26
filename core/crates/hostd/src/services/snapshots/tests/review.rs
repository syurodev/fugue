//! The priming, the clean-up, the directories that do not answer and the places no turn records.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use fugue_platform::clock::FakeClock;
use fugue_snapshot::BaselineStatus;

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

#[test]
fn the_runtime_and_socket_directories_are_the_hosts_own() {
    let env = HashMap::from([(ENV_DATA_DIR, "/d"), (ENV_RUNTIME_DIR, "/run/u")]);
    let cfg = Config::from_env(|key| env.get(key).map(|value| (*value).to_owned())).unwrap();
    let dirs = host::private_dirs(&cfg, Path::new("/s/fugue.sock"), Path::new("/run/u"));
    assert!(dirs.contains(&PathBuf::from("/run/u/fugue")) && dirs.contains(&PathBuf::from("/s")), "{dirs:?}");
}
