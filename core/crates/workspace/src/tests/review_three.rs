//! What the review of the host service found in the model: each test fails without its fix.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use fugue_storage::rusqlite::Connection;

use super::Fixture;
use crate::config::{validate_config, Tier};
use crate::files::{FileIndex, OpenFileRef, OpenFiles};
use crate::{Error, Kind, Records, Result};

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

/// A database that cannot be reached for the step `at`.
struct Failing<'a> {
    db: &'a Connection,
    steps: AtomicUsize,
    at: usize,
}

impl Records for Failing<'_> {
    fn run<T: Send + 'static>(&self, step: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T> {
        match self.steps.fetch_add(1, Ordering::Relaxed) == self.at {
            true => Err(Error::unreached()),
            false => step(self.db),
        }
    }
}

#[test]
fn a_change_whose_record_cannot_be_saved_leaves_the_workspace_readable() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let config = ws.dir.join("fugue.toml");
    let edited = std::fs::read_to_string(&config).unwrap() + "\n# a comment\n";
    // The first step reads the record, the second saves it.
    let failing = || Failing { db: &fx.db, steps: AtomicUsize::new(0), at: 1 };

    let update = fx.service.update_config(&failing(), &ws.id, edited.as_bytes(), &ws.config_hash);
    assert_eq!(update.err().unwrap().kind, Kind::WriteFailed);
    let read = fx.service.get(&fx.db, &ws.id).unwrap();

    // The same for an edit made outside, which a read adopts.
    std::fs::write(&config, edited + "# another\n").unwrap();
    assert_eq!(fx.service.get(&failing(), &read.id).err().unwrap().kind, Kind::WriteFailed);
    fx.service.get(&fx.db, &ws.id).unwrap();
}

#[test]
fn an_edit_taken_back_by_hand_does_not_refuse_later_changes() {
    let fx = Fixture::new();
    let (_, ws) = fx.workspace();
    let config = ws.dir.join("fugue.toml");
    let accepted = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{accepted}\n[policy]\nlanguage_servers = \"allow\"\n")).unwrap();
    assert!(fx.service.get(&fx.db, &ws.id).unwrap().pending_confirmation);

    std::fs::write(&config, &accepted).unwrap();
    let read = fx.service.get(&fx.db, &ws.id).unwrap();
    assert!(!read.pending_confirmation);
    fx.service.update_config(&fx.db, &ws.id, format!("{accepted}\n# kept\n").as_bytes(), &read.config_hash).unwrap();
}

#[test]
fn an_error_does_not_print_the_key_it_is_about() {
    let typed = b"\"password = sample-value-123\" = 1\n";
    let error = validate_config(Tier::Workspace, typed).err().unwrap();
    assert!(!format!("{error:?} {error}").contains("sample-value-123"));
}

#[test]
fn a_window_with_no_file_takes_no_place_among_the_sets() {
    let fx = Fixture::new();
    let (repo, ws) = fx.workspace();
    std::fs::write(repo.join("a"), "1").unwrap();
    let file = OpenFileRef { workspace_id: ws.id.clone(), root_name: "repo".to_owned(), path: "a".to_owned() };
    let mut open = OpenFiles::new();
    let mut set = |window: usize, files: &[OpenFileRef]| open.set(&fx.service, std::slice::from_ref(&ws), "c", &window.to_string(), files);
    for window in 0..64 {
        set(window, std::slice::from_ref(&file)).unwrap();
    }
    assert_eq!(set(64, &[]).unwrap(), 0);
    assert_eq!(set(64, std::slice::from_ref(&file)).err().unwrap().kind, Kind::TooManyOpenFiles);
}

/// Two ids that differ only in letter case would be one home: a candidate file is refused, and a
/// stored one still loads, so that the host starts.
#[test]
fn account_ids_that_differ_only_in_case_are_refused() {
    let text = b"[host.extra_accounts]\nclaude = [\"work\", \"Work\"]\n";
    assert_eq!(validate_config(Tier::Global, text).err().unwrap().kind, Kind::ConfigInvalid);
    validate_config(Tier::Global, b"[host.extra_accounts]\nclaude = [\"work\", \"home\"]\n").unwrap();
    crate::config::decode(Tier::Global, text, "").unwrap();
}
