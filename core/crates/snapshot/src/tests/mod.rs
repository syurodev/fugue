//! Shared test support: temporary directories, an engine whose environment points into them, and
//! helpers to shape a work tree. No test reads the user's home or git configuration.

#![allow(clippy::disallowed_methods)]

mod baselines;
mod bounds;
mod damage;
mod edges;
mod ending;
mod hostile;
mod ignored;
mod looks;
mod missed;
mod nested;
// The vectors hold names that are not UTF-8, which only Linux file systems take.
#[cfg(target_os = "linux")]
mod parity;
mod parity_turns;
mod review_engine;
mod review_host;
mod review_rules;
mod review_small;
mod scan_flags;
mod stubs;
mod turns;
mod untouched;

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::SystemTime;

use fugue_platform::clock::FakeClock;
use fugue_platform::ids::{OsRandom, UuidV7};

use crate::diff::Change;
use crate::git::{locate, Availability, HostEnv, LocateOptions};
use crate::limits::Limits;
use crate::repo::{Captured, Context, Repo, Slot};
use crate::store::{Config, Store};
use crate::turns::{Root, Turns};

/// A directory of its own, removed when dropped.
pub(crate) struct Temp(pub(crate) PathBuf);

impl Temp {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!("fugue-snapshot-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn host_env(home: &Path) -> HostEnv {
    HostEnv { path: std::env::var_os("PATH").unwrap(), home: Some(home.to_path_buf()), xdg_config_home: Some(home.join(".config")) }
}

pub(crate) async fn real_git(home: &Path) -> Availability {
    let found = locate(&LocateOptions::default(), &host_env(home)).await;
    assert!(found.path.is_some(), "no git: {}", found.reason);
    found
}

/// A git of the test's own, run with a configuration of its own.
pub(crate) fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

/// An engine over temporary directories: a home, a data directory and one work tree.
pub(crate) struct Fixture {
    pub(crate) temp: Temp,
    pub(crate) home: PathBuf,
    pub(crate) data: PathBuf,
    pub(crate) tree: PathBuf,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let temp = Temp::new();
        let (home, data, tree) = (temp.0.join("home"), temp.0.join("data"), temp.0.join("work"));
        for dir in [&home, &data, &tree] {
            std::fs::create_dir_all(dir).unwrap();
        }
        Self { temp, home, data, tree }
    }

    pub(crate) async fn config(&self, limits: Limits) -> Config {
        Config {
            dir: self.data.join("snapshots"),
            git: real_git(&self.home).await,
            env: host_env(&self.home),
            limits,
            protected: vec![self.data.clone()],
        }
    }

    pub(crate) async fn engine(&self) -> Engine {
        self.engine_with(Limits::default()).await
    }

    pub(crate) async fn engine_with(&self, limits: Limits) -> Engine {
        Engine::new(Store::new(self.config(limits).await), &self.tree).await
    }

    pub(crate) async fn turns_with(&self, config: Config) -> (Turns, Arc<FakeClock>) {
        turns(config)
    }

    pub(crate) async fn turns(&self) -> (Turns, Arc<FakeClock>) {
        turns(self.config(Limits::default()).await)
    }

    pub(crate) fn roots(&self) -> Vec<Root> {
        vec![Root::single(&self.tree)]
    }
}

pub(crate) fn turns(config: Config) -> (Turns, Arc<FakeClock>) {
    // From now, because the idle age of a shadow repository is measured against file times.
    let clock = Arc::new(FakeClock::new(SystemTime::now()));
    let ids = Arc::new(UuidV7::new(clock.clone(), Arc::new(OsRandom)));
    (Turns::new(Store::new(config), ids, clock.clone()), clock)
}

/// The engine's own steps on one work tree.
pub(crate) struct Engine {
    pub(crate) context: Context,
    pub(crate) repo: Arc<Repo>,
    taken: AtomicU64,
}

impl Engine {
    pub(crate) async fn new(store: Store, tree: &Path) -> Self {
        let context = store.context(&[]).await.unwrap();
        let repo = store.repo(tree).unwrap();
        Self { context, repo, taken: AtomicU64::new(0) }
    }

    pub(crate) async fn try_snap(&self) -> crate::error::Result<Captured> {
        let id = format!("cp{}", self.taken.fetch_add(1, Ordering::Relaxed));
        self.repo.capture(&self.context, &id, Slot::Before, &[]).await
    }

    pub(crate) async fn snap(&self) -> Captured {
        self.try_snap().await.unwrap()
    }

    pub(crate) async fn diff(&self, from: &str, to: &str) -> Vec<Change> {
        let lease = self.repo.lock().await.unwrap();
        self.repo.diff(&self.context, &lease, from, to).await.unwrap()
    }

    /// The paths of a tree, as git lists them.
    pub(crate) fn paths(&self, tree: &str) -> Vec<String> {
        let out = git(&self.repo.git_dir, &["--git-dir=.", "ls-tree", "-r", "-z", "--name-only", tree]);
        out.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect()
    }
}

pub(crate) fn path_of(root: &Path, rel: &[u8]) -> PathBuf {
    root.join(OsStr::from_bytes(rel))
}

pub(crate) fn write(root: &Path, rel: &str, data: impl AsRef<[u8]>) {
    write_bytes(root, rel.as_bytes(), data.as_ref());
}

pub(crate) fn write_bytes(root: &Path, rel: &[u8], data: &[u8]) {
    let path = path_of(root, rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

pub(crate) fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A shell script that can be run. Another process writes it: a file this process had open for
/// writing cannot be run while a command that was started meanwhile still holds the descriptor.
pub(crate) fn script(path: &Path, body: &str) {
    use std::io::Write as _;
    let mut shell = std::process::Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    shell.stdin.take().unwrap().write_all(format!("#!/bin/sh\n{body}\n").as_bytes()).unwrap();
    assert!(shell.wait().unwrap().success());
}

/// Whether any object of a shadow repository holds `needle`.
pub(crate) fn held(shadow: &Path, needle: &str) -> bool {
    let all = git(shadow, &["--git-dir=.", "cat-file", "--batch-all-objects", "--batch"]);
    all.windows(needle.len()).any(|window| window == needle.as_bytes())
}

/// The shadow repository of `tree` under the data directory `data`.
pub(crate) fn shadow(data: &Path, tree: &Path) -> PathBuf {
    data.join("snapshots").join(crate::repo::project_key(tree).unwrap().0)
}

pub(crate) fn named(changes: &[Change]) -> Vec<(String, &'static str)> {
    changes.iter().map(|c| (c.path_text(), c.kind.as_str())).collect()
}
