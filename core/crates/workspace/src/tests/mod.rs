//! Tests of the workspace model, over temporary directories.

mod checkout;
mod files;
mod files_hostile;
mod parity;
mod paths;
mod review;
mod review_three;
mod review_two;
mod runtime;
mod service;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use fugue_platform::clock::FakeClock;
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_storage::rusqlite::Connection;

use crate::{Paths, Root, RootSpec, Workspace, Workspaces};

/// A directory that is removed with everything in it.
pub(crate) struct TempDir(pub PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("fugue-ws-{}-{n}", std::process::id()));
            // Only a directory made here is used, and removed: never one left behind, or a link.
            match std::fs::create_dir(&dir) {
                Ok(()) => return Self(std::fs::canonicalize(dir).unwrap()),
                Err(err) => assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists, "no temporary directory"),
            }
        }
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub(crate) fn dir(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    pub(crate) fn file(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct Fixture {
    pub tmp: TempDir,
    pub db: Connection,
    pub service: Workspaces,
    pub clock: Arc<FakeClock>,
    /// The workspaces the policy hook named.
    pub changed: Arc<Mutex<Vec<String>>>,
}

pub(crate) fn spec(name: &str, path: &Path, access: &str) -> RootSpec {
    Root { name: name.to_owned(), path: path.to_string_lossy().into_owned(), access: access.to_owned() }
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let tmp = TempDir::new();
        let home = tmp.dir("home");
        let data = tmp.dir("data");
        let runtime = tmp.dir("run");
        tmp.dir("tmp");
        // The calls take a connection; no store, data directory or second thread is wanted here.
        #[allow(clippy::disallowed_methods)]
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../../../internal/storage/migrations/0008_workspaces.sql")).unwrap();
        let clock = Arc::new(FakeClock::new(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000)));
        let changed = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&changed);
        let paths = Paths::resolve(None, &home, &data, &runtime).unwrap();
        let ids = Arc::new(UuidV7::new(clock.clone(), Arc::new(OsRandom)));
        let mut service =
            Workspaces::new(paths, &home, clock.clone(), ids, Arc::new(move |id: &str| seen.lock().unwrap().push(id.to_owned())));
        service.temp_dir = tmp.path("tmp");
        Self { tmp, db, service, clock, changed }
    }

    /// A workspace with one writable root `repo`.
    pub(crate) fn workspace(&self) -> (PathBuf, Workspace) {
        let repo = self.tmp.dir("repo");
        let workspace = self.service.create(&self.db, "w", &[spec("repo", &repo, "rw")]).unwrap();
        (repo, workspace)
    }
}
