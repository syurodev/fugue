//! The service over a real git and a real engine, in directories of the test.

#![allow(clippy::disallowed_methods)]

mod review;

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::Sequence;
use fugue_snapshot::{BaselineStatus, HostEnv};

use super::{one_clean_up, Setup, Snapshots, TURN_CAP};
use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::services::vendor::TurnSnapshots;
use crate::state::HostState;

const SESSION: &str = "s-1";

struct Host {
    dir: PathBuf,
    snapshots: Arc<Snapshots>,
    state: Arc<HostState>,
}

impl Host {
    /// A host whose user's home is `<dir>/home` and whose data directory is `<dir>/data`.
    async fn start() -> Self {
        Self::with(|_, _| {}).await
    }

    /// `adjust` sees the directory of the test before the service is built.
    async fn with(adjust: impl FnOnce(&Path, &mut Setup)) -> Self {
        static DIRS: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("fugue-hostd-ts-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        for sub in ["", "data", "home", "repo"] {
            fs::DirBuilder::new().mode(0o700).recursive(true).create(dir.join(sub)).unwrap();
        }
        let dir = fs::canonicalize(&dir).unwrap();
        let logger = Arc::new(HostLogger::open(&dir.join("data"), fugue_rpc::current_euid().unwrap(), LogLevel::Debug).unwrap());
        let state = HostState::for_test(fugue_rpc::ShutdownHandle::new().0);
        let env = HostEnv { path: std::env::var_os("PATH").unwrap_or_default(), home: Some(dir.join("home")), xdg_config_home: None };
        let mut setup = Setup {
            data_dir: dir.join("data"),
            private_dirs: Vec::new(),
            env,
            vars: Vec::new(),
            turn_cap: TURN_CAP,
            clock: Arc::new(SystemClock),
            ids: Arc::new(Sequence::new("snap")),
            logger,
            state: Arc::clone(&state),
        };
        adjust(&dir, &mut setup);
        Self { snapshots: Snapshots::open(setup).await.unwrap(), dir, state }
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
    host.snapshots.close(TURN_CAP).await;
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
        "Library/Keychains/login.keychain",
        "snap/firefox/common/logins.json",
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

/// The count the idle stop of the host waits for.
#[tokio::test]
async fn the_end_of_a_turn_and_a_clean_up_are_counted_while_they_run() {
    let host = Host::start().await;
    let repo = host.dir.join("repo");
    write(&repo.join("a.txt"), "one\n");
    let at_work = host.snapshots.at_work();
    let baseline = host.snapshots.begin(SESSION, &repo).await;
    host.snapshots.track(SESSION, "t-1", &repo);
    write(&repo.join("a.txt"), "two\n");

    let mut end = host.snapshots.end(SESSION, "t-1", baseline);
    assert!(futures::poll!(&mut end).is_pending());
    assert_eq!(*at_work.borrow(), 1);
    end.await;
    assert_eq!(*at_work.borrow(), 0);

    // One that the stop of its session gives up is counted no longer.
    let baseline = host.snapshots.begin(SESSION, &repo).await;
    host.snapshots.track(SESSION, "t-2", &repo);
    write(&repo.join("a.txt"), "three\n");
    let mut given_up = host.snapshots.end(SESSION, "t-2", baseline);
    assert!(futures::poll!(&mut given_up).is_pending());
    assert_eq!(*at_work.borrow(), 1);
    drop(given_up);
    assert_eq!(*at_work.borrow(), 0);

    let snapshots = &host.snapshots;
    let mut clean_up = std::pin::pin!(one_clean_up(&snapshots.turns, &snapshots.logger, &snapshots.at_work));
    assert!(futures::poll!(&mut clean_up).is_pending());
    assert_eq!(*at_work.borrow(), 1);
    clean_up.await;
    assert_eq!(*at_work.borrow(), 0);
    host.snapshots.close(TURN_CAP).await;
}

#[tokio::test]
async fn the_clean_up_the_service_starts_is_counted() {
    let host = Host::start().await;
    let mut at_work = host.snapshots.at_work();
    // The clock jumps to the first clean-up; a count that never comes ends the wait two days on.
    tokio::time::pause();
    let day = std::time::Duration::from_secs(24 * 60 * 60);
    let counted = matches!(tokio::time::timeout(2 * day, at_work.wait_for(|count| *count == 1)).await, Ok(Ok(_)));
    assert!(counted);
    tokio::time::resume();
    host.snapshots.close(TURN_CAP).await;
}

/// A git of the test's own that never ends its `write-tree`, and says which process it is.
fn held_git(dir: &Path) -> PathBuf {
    let real = git(dir, &["--exec-path"]);
    let real = Path::new(real.trim()).join("git");
    let (bin, pid) = (dir.join("bin"), dir.join("pid"));
    fs::create_dir_all(&bin).unwrap();
    let script = format!(
        "#!/bin/sh\nfor a; do\n  if [ \"$a\" = write-tree ]; then\n    echo $$ > '{pid}.new' && /bin/mv '{pid}.new' '{pid}'\n    exec /bin/sleep 600\n  fi\ndone\nexec '{real}' \"$@\"\n",
        pid = pid.display(),
        real = real.display(),
    );
    // Written by another process: one this process has open for writing cannot be run.
    let mut shell = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(bin.join("git"))
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut shell.stdin.take().unwrap(), script.as_bytes()).unwrap();
    assert!(shell.wait().unwrap().success());
    bin
}

/// A forced exit drops nothing, and git runs in process groups of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_forced_exit_ends_the_git_the_snapshots_run() {
    let host = Host::with(|dir, setup| {
        setup.env.path = held_git(dir).into();
        // The turn would otherwise end the command itself.
        setup.turn_cap = std::time::Duration::from_secs(600);
    })
    .await;
    let repo = host.dir.join("repo");
    write(&repo.join("a.txt"), "one\n");
    let (snapshots, cwd) = (Arc::clone(&host.snapshots), repo.clone());
    let begun = tokio::spawn(async move { snapshots.begin(SESSION, &cwd).await });
    let pid = host.dir.join("pid");
    let in_time = std::time::Duration::from_secs(20);
    tokio::time::timeout(in_time, async {
        while !pid.is_file() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    host.state.before_forced_exit();

    // Below the 30 s the engine gives a command.
    assert_eq!(tokio::time::timeout(in_time, begun).await.unwrap().unwrap(), None);
    let pid: u32 = fs::read_to_string(&pid).unwrap().trim().parse().unwrap();
    assert!(!cfg!(target_os = "linux") || !Path::new(&format!("/proc/{pid}")).exists(), "git goes on");
    host.snapshots.close(TURN_CAP).await;
}
