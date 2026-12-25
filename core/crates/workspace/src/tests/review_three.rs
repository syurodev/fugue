//! What the review of the host service found in the model: each test fails without its fix.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use fugue_storage::rusqlite::Connection;

use super::{spec, Fixture};
use crate::files::{FileIndex, OpenFileRef, OpenFiles};
use crate::{Kind, Records, Result};

#[test]
fn the_runtime_directory_is_not_read_through_a_root_above_it() {
    let fx = Fixture::new();
    fx.tmp.file("run/secret-socket-token", "hunter2");
    fx.tmp.file("plain", "x");
    // A root that holds the runtime directory.
    let ws = fx.service.create(&fx.db, "w", &[spec("all", &fx.tmp.0, "ro")]).unwrap();

    let denied = |kind: Option<Kind>| assert_eq!(kind, Some(Kind::PathDenied));
    denied(fx.service.read_file(&ws, "", "run/secret-socket-token", 0, 0).err().map(|e| e.kind));
    denied(fx.service.list_dir(&ws, "", "run").err().map(|e| e.kind));
    denied(fx.service.hash_file(&ws, "", "run/secret-socket-token").err().map(|e| e.kind));
    denied(fx.service.read_local_file(&ws, "", "run/secret-socket-token", 0, 0).err().map(|e| e.kind));
    denied(fx.service.write_file(&ws, "", "run/secret-socket-token", "0", "y").err().map(|e| e.kind));
    let found = FileIndex::new().find(&fx.service, &ws, "secret-socket", 0).unwrap();
    assert!(found.matches.is_empty());
    // Nothing of it is watched either.
    let file = OpenFileRef { workspace_id: ws.id.clone(), root_name: "all".to_owned(), path: "run/secret-socket-token".to_owned() };
    let mut open = OpenFiles::new();
    let refused = open.set(&fx.service, std::slice::from_ref(&ws), "c", "w", std::slice::from_ref(&file)).err();
    denied(refused.map(|e| e.kind));
}

#[test]
fn deleting_a_workspace_that_is_not_there_says_not_found() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let unknown = "01890a5d-ac96-774b-bcce-b302099a8057";
    let err = fx.service.delete(&fx.db, unknown, &ws.config_hash, "w").err().unwrap();
    assert_eq!(err.kind, Kind::NotFound);
    fx.service.delete(&fx.db, &ws.id, &ws.config_hash, "w").unwrap();
    let err = fx.service.delete(&fx.db, &ws.id, &ws.config_hash, "w").err().unwrap();
    assert_eq!(err.kind, Kind::NotFound);
}

/// A database whose record another writer changes right before the step `before`.
struct Meddling<'a> {
    db: &'a Connection,
    steps: AtomicUsize,
    before: usize,
}

impl Records for Meddling<'_> {
    fn run<T: Send + 'static>(&self, step: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T> {
        if self.steps.fetch_add(1, Ordering::Relaxed) == self.before {
            self.db.execute("UPDATE workspaces SET config_revision = config_revision + 1", []).unwrap();
        }
        step(self.db)
    }
}

#[test]
fn a_record_changed_between_the_check_and_the_commit_is_not_overwritten() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let revision = || -> i64 { fx.db.query_row("SELECT config_revision FROM workspaces", [], |row| row.get(0)).unwrap() };
    let had = revision();
    // The first step reads the record, the second commits.
    let meddling = Meddling { db: &fx.db, steps: AtomicUsize::new(0), before: 1 };
    let err = fx.service.reject_config(&meddling, &ws.id, &ws.config_hash).err().unwrap();
    assert_eq!(err.kind, Kind::ConfigChanged);
    // Only the other writer's change is there.
    assert_eq!(revision(), had + 1);
}

#[test]
fn a_search_that_is_stopped_answers_nothing_and_keeps_no_list() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    fx.tmp.file("repo/first", "x");
    let index = FileIndex::new();
    let stopped = index.find_until(&fx.service, &ws, "", 0, &AtomicBool::new(true)).unwrap();
    assert!(stopped.matches.is_empty());
    std::fs::write(repo.join("second"), "x").unwrap();
    assert_eq!(index.find(&fx.service, &ws, "", 0).unwrap().matches.len(), 2);
}
