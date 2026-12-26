//! The service over a real git and a real engine, in directories of the test.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::Sequence;
use fugue_snapshot::{BaselineStatus, HostEnv};
use tokio_util::sync::CancellationToken;

use super::{Setup, Snapshots, Warming};
use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::services::vendor::TurnSnapshots;

const SESSION: &str = "s-1";

struct Host {
    dir: PathBuf,
    snapshots: Arc<Snapshots>,
}

impl Host {
    /// A host whose user's home is `<dir>/home` and whose data directory is `<dir>/data`.
    async fn start() -> Self {
        static DIRS: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("fugue-hostd-ts-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        for sub in ["", "data", "home", "repo"] {
            fs::DirBuilder::new().mode(0o700).recursive(true).create(dir.join(sub)).unwrap();
        }
        let dir = fs::canonicalize(&dir).unwrap();
        let logger = Arc::new(HostLogger::open(&dir.join("data"), fugue_rpc::current_euid().unwrap(), LogLevel::Debug).unwrap());
        let env = HostEnv { path: std::env::var_os("PATH").unwrap_or_default(), home: Some(dir.join("home")), xdg_config_home: None };
        let setup = Setup {
            data_dir: dir.join("data"),
            private_dirs: Vec::new(),
            env,
            clock: Arc::new(SystemClock),
            ids: Arc::new(Sequence::new("snap")),
            logger,
        };
        Self { snapshots: Snapshots::open(setup).await.unwrap(), dir }
    }

    /// One turn in `cwd` whose work is `work`.
    async fn turn(&self, turn: &str, cwd: &Path, work: impl FnOnce()) -> fugue_snapshot::TurnEnd {
        let baseline = self.snapshots.begin(SESSION, cwd).await;
        assert!(baseline.is_some(), "no baseline was taken");
        self.snapshots.track(SESSION, turn, cwd);
        work();
        self.snapshots.end(SESSION, turn, baseline).await
    }

    fn listed(ended: &fugue_snapshot::TurnEnd) -> Vec<String> {
        ended.content.iter().flat_map(|content| content.files.iter().map(|file| file.path.clone())).collect()
    }

    /// Whether any shadow repository holds `content` as a blob.
    fn stored(&self, content: &str) -> bool {
        let probe = self.dir.join("probe");
        fs::write(&probe, content).unwrap();
        let hash = git(&self.dir, &["hash-object", "probe"]);
        let shadows = fs::read_dir(self.dir.join("data/snapshots")).unwrap().map(|entry| entry.unwrap().path());
        let mut shadows = shadows.filter(|path| path.join("HEAD").is_file()).peekable();
        assert!(shadows.peek().is_some(), "there is no shadow repository to look into");
        shadows.any(|shadow| {
            let found = Command::new("git").arg("--git-dir").arg(shadow).args(["cat-file", "-e", hash.trim()]).output().unwrap();
            found.status.success()
        })
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?} failed");
    String::from_utf8(out.stdout).unwrap()
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[tokio::test]
async fn a_turn_lists_its_changes_and_serves_the_start_until_the_session_ends() {
    let host = Host::start().await;
    let repo = host.dir.join("repo");
    write(&repo.join("a.txt"), "one\n");
    host.snapshots.attach(SESSION, &repo);
    let ended = host.turn("t-1", &repo, || write(&repo.join("a.txt"), "one\ntwo\n")).await;
    assert_eq!((ended.metadata.status.as_str(), ended.metadata.files_modified, ended.metadata.lines_added), ("complete", 1, 1));
    assert_eq!(Host::listed(&ended), ["a.txt"]);
    let view = host.snapshots.baseline(SESSION, &repo.join("a.txt"));
    assert_eq!((view.status, view.content.as_str(), view.turn_id.as_str()), (BaselineStatus::Available, "one", "t-1"));
    assert!(view.file_existed);
    host.snapshots.release(SESSION);
    assert_eq!(host.snapshots.baseline(SESSION, &repo.join("a.txt")).status, BaselineStatus::None);
    assert_eq!(host.snapshots.turns.held(), 0);
    host.snapshots.close(super::TURN_CAP).await.unwrap();
}

#[tokio::test]
async fn a_repository_inside_the_directory_is_recorded_too() {
    let host = Host::start().await;
    let repo = host.dir.join("repo");
    let inner = repo.join("libs/inner");
    write(&inner.join("b.txt"), "one\n");
    git(&inner, &["init", "-q"]);
    write(&repo.join("a.txt"), "one\n");
    let ended = host.turn("t-1", &repo, || write(&inner.join("b.txt"), "two\n")).await;
    assert_eq!(ended.metadata.status, "complete");
    assert_eq!(Host::listed(&ended), ["libs/inner/b.txt"]);
    assert_eq!(host.snapshots.baseline(SESSION, &inner.join("b.txt")).content, "one");
}

#[tokio::test]
async fn a_session_in_the_home_directory_records_no_credential() {
    let host = Host::start().await;
    let home = host.dir.join("home");
    let secrets = [
        ".ssh/id_key",
        ".netrc",
        ".git-credentials",
        ".aws/credentials",
        ".claude/.credentials.json",
        ".codex/auth.json",
        ".config/gh/hosts.yml",
    ];
    for (at, name) in secrets.iter().enumerate() {
        write(&home.join(name), &format!("credential {at} before\n"));
    }
    write(&home.join("notes.txt"), "one\n");
    let ended = host
        .turn("t-1", &home, || {
            for (at, name) in secrets.iter().enumerate() {
                write(&home.join(name), &format!("credential {at} after\n"));
            }
            write(&home.join("notes.txt"), "two\n");
        })
        .await;
    assert_eq!(Host::listed(&ended), ["notes.txt"]);
    assert!(host.stored("one\n"), "the check finds what is stored");
    for (at, name) in secrets.iter().enumerate() {
        assert!(!host.stored(&format!("credential {at} before\n")), "{name} was stored");
        assert!(!host.stored(&format!("credential {at} after\n")), "{name} was stored");
        assert_eq!(host.snapshots.baseline(SESSION, &home.join(name)).status, BaselineStatus::None, "{name}");
    }
}

#[tokio::test]
async fn a_turn_that_adds_a_key_gets_a_notice_that_does_not_hold_it() {
    let host = Host::start().await;
    let repo = host.dir.join("repo");
    let key = format!("AKIA{}", "Q7Z3M9K2P5R8T1WX");
    let ended = host.turn("t-1", &repo, || write(&repo.join("deploy.cfg"), &format!("aws_access_key_id = {key}\n"))).await;
    let (metadata, content) = ended.notice.unwrap();
    assert_eq!((metadata.code.as_str(), metadata.findings), ("possible_secret", 1));
    assert!(!content.text.contains(&key));
}

#[tokio::test]
async fn a_start_waits_for_the_priming_of_its_session() {
    let host = Host::start().await;
    let repo = host.dir.join("repo");
    write(&repo.join("a.txt"), "one\n");
    let priming = CancellationToken::new();
    host.snapshots.warming().insert(SESSION.to_owned(), Warming { task: None, done: priming.clone() });
    let mut begin = host.snapshots.begin(SESSION, &repo);
    // Asked first on every poll, it would be done first without the wait: the other session
    // reads the same directory, behind it.
    tokio::select! {
        biased;
        _ = &mut begin => panic!("the start did not wait for the priming"),
        other = host.snapshots.begin("s-2", &repo) => assert!(other.is_some()),
    }
    priming.cancel();
    assert!(begin.await.is_some());
}

#[tokio::test]
async fn a_directory_that_cannot_be_recorded_does_not_stop_the_turn() {
    let host = Host::start().await;
    // Inside the data directory: the engine refuses it.
    let inside = host.dir.join("data");
    host.snapshots.attach(SESSION, &inside);
    let baseline = host.snapshots.begin(SESSION, &inside).await;
    assert!(baseline.is_none());
    host.snapshots.track(SESSION, "t-1", &inside);
    let ended = host.snapshots.end(SESSION, "t-1", baseline).await;
    assert_eq!(ended.metadata.status, "unavailable");
    assert!(ended.content.is_none() && ended.notice.is_none());
}
