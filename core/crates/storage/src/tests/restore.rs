use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;

use fugue_platform::errcode::Code;
use fugue_platform::ids::Sequence;
use rusqlite::Connection;

use super::backup::{copies, copy_of, damage, go_start, private_file, rows, rust_start};
use super::{clock, mode, TempDir};
use crate::backup::{restore_on, restore_stopping, Step};
use crate::{list_backups, restore_backup, restore_unfinished, Store, BACKUPS_DIR, DB_FILE_NAME};

pub(super) const COPY: &str = "pre-rust-000001-go-1";

/// A directory the Go host wrote `from go` into and a Rust host then `from rust`, with the copy
/// [`COPY`] between the two.
pub(super) async fn written_by_both() -> (TempDir, Sequence) {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    go_start(dir.path(), "go-1", "INSERT INTO vault_meta VALUES ('from go', x'00')");
    private_file(&dir.join("workspaces/w1/accepted.toml"), "before");
    rust_start(dir.path(), &ids, "INSERT INTO vault_meta VALUES ('from rust', x'00')").await;
    private_file(&dir.join("workspaces/w1/accepted.toml"), "after");
    (dir, ids)
}

pub(super) fn kept(dir: &Path) -> Vec<String> {
    copies(dir).into_iter().filter(|name| name.starts_with("replaced-")).collect()
}

fn inode(path: &Path) -> u64 {
    fs::metadata(path).unwrap().ino()
}

#[tokio::test]
async fn a_restore_puts_the_copy_back_and_keeps_what_it_replaced() {
    let (dir, ids) = written_by_both().await;
    let store = Store::open(dir.path(), &clock(), &ids).unwrap();
    let held = restore_backup(dir.path(), COPY).unwrap_err();
    assert_eq!(held.code(), Code::FailedPrecondition, "a host runs: {held}");
    store.close(super::backup::LONG).await.unwrap();
    for unknown in ["", "pre-rust-000002-go-1", "../backups/pre-rust-000001-go-1", "rust-hosts"] {
        assert_eq!(restore_backup(dir.path(), unknown).unwrap_err().code(), Code::NotFound, "{unknown}");
    }
    // A journal left by the host being left behind must not be played into the copy.
    private_file(&dir.join(&format!("{DB_FILE_NAME}-journal")), "stale");
    let current = inode(&dir.join(DB_FILE_NAME));

    let replaced = restore_backup(dir.path(), COPY).unwrap().unwrap();

    assert_eq!(replaced, "replaced-000001-by-restore");
    assert!(!dir.join(&format!("{DB_FILE_NAME}-journal")).exists());
    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go"]);
    assert_eq!(mode(&dir.join(DB_FILE_NAME)), 0o600);
    assert_eq!(fs::read_to_string(dir.join("workspaces/w1/accepted.toml")).unwrap(), "before");
    let kept_at = dir.join(BACKUPS_DIR).join(&replaced);
    assert_eq!(inode(&kept_at.join(DB_FILE_NAME)), current, "the database itself is kept, not a copy of it");
    assert_eq!(fs::read_to_string(kept_at.join("workspaces/w1/accepted.toml")).unwrap(), "after");
    assert_eq!((mode(&kept_at), mode(&kept_at.join(DB_FILE_NAME))), (0o700, 0o600));
}

/// Nothing kept is ever removed, and each can be put back by its name.
#[tokio::test]
async fn every_replaced_database_stays_and_can_be_put_back() {
    let (dir, ids) = written_by_both().await;
    rust_start(dir.path(), &ids, "INSERT INTO vault_meta VALUES ('newest', x'00')").await;
    let first = restore_backup(dir.path(), COPY).unwrap().unwrap();
    for _ in 0..3 {
        restore_backup(dir.path(), COPY).unwrap();
    }
    assert_eq!(kept(dir.path()).len(), 4);
    let listed = list_backups(dir.path()).unwrap();
    assert!(listed.iter().all(|backup| backup.bytes > 0), "{listed:?}");

    restore_backup(dir.path(), &first).unwrap();

    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go", "from rust", "newest"]);
}

/// Stopped between any two changes, as by a kill, a restore leaves the old database or the copy
/// under `fugue.db`, never none. The next Rust start or restore undoes it in the first case and
/// finishes it in the second.
#[tokio::test]
async fn a_restore_stopped_anywhere_is_undone_or_finished_at_the_next_start() {
    let stops = [(Step::Staged, false), (Step::Kept, false), (Step::Cleared, false), (Step::Renamed, true), (Step::Accepted, true)];
    for (stop, replaced) in stops {
        let (dir, ids) = written_by_both().await;

        let stopped = restore_stopping(dir.path(), COPY, &|step| step == stop).unwrap_err();

        assert!(stopped.to_string().contains("stopped after"), "{stopped}");
        let database = dir.join(DB_FILE_NAME);
        let expected: &[&str] = if replaced { &["from go"] } else { &["from go", "from rust"] };
        assert_eq!(rows(&database), expected, "{stop:?}");

        rust_start(dir.path(), &ids, "SELECT 1").await;

        assert!(!dir.join(&format!("{DB_FILE_NAME}.restoring")).exists(), "{stop:?}");
        assert!(!dir.join(BACKUPS_DIR).join(".replacing").exists(), "{stop:?}");
        assert_eq!(rows(&database), expected, "{stop:?}");
        let accepted = fs::read_to_string(dir.join("workspaces/w1/accepted.toml")).unwrap();
        assert_eq!(accepted, if replaced { "before" } else { "after" }, "{stop:?}");
        assert_eq!(kept(dir.path()).len(), usize::from(replaced), "{stop:?}");
        for name in kept(dir.path()) {
            assert_eq!(rows(&copy_of(dir.path(), &name)), ["from go", "from rust"], "{stop:?}");
            assert!(!dir.join(BACKUPS_DIR).join(&name).join("from").exists(), "{stop:?}");
        }
    }
}

#[tokio::test]
async fn a_restore_run_again_after_a_stopped_one_keeps_the_database_once() {
    for stop in [Step::Staged, Step::Kept, Step::Cleared] {
        let (dir, _) = written_by_both().await;
        restore_stopping(dir.path(), COPY, &|step| step == stop).unwrap_err();

        let replaced = restore_backup(dir.path(), COPY).unwrap().unwrap();

        assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go"], "{stop:?}");
        assert_eq!(kept(dir.path()), std::slice::from_ref(&replaced), "{stop:?}");
        assert_eq!(rows(&copy_of(dir.path(), &replaced)), ["from go", "from rust"], "{stop:?}");
    }
}

/// A log or journal SQLite cannot read stays with the database it was beside, also when the
/// restore that had already taken it from the database's side was stopped: the next one gives it
/// back before it starts.
#[tokio::test]
async fn a_log_that_only_the_kept_name_still_has_is_not_removed() {
    let (not_one, only_its_start) = ("no longer a database", "SQLite format 3\0 and then nothing a database has");
    for (broken, side) in [(not_one, "-wal"), (only_its_start, "-wal"), (not_one, "-journal")] {
        let (dir, _) = written_by_both().await;
        fs::write(dir.join(DB_FILE_NAME), broken).unwrap();
        private_file(&dir.join(&format!("{DB_FILE_NAME}{side}")), "its log");
        restore_stopping(dir.path(), COPY, &|step| step == Step::Cleared).unwrap_err();

        restore_backup(dir.path(), COPY).unwrap();

        let logs: Vec<_> = kept(dir.path())
            .iter()
            .filter_map(|name| fs::read_to_string(dir.join(BACKUPS_DIR).join(name).join(format!("{DB_FILE_NAME}{side}"))).ok())
            .collect();
        assert_eq!(logs, ["its log"], "{broken} {side}");
    }
}

/// What a host that died left in a write-ahead log is part of the database that is kept.
#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn the_kept_database_holds_what_its_write_ahead_log_held() {
    let (dir, _) = written_by_both().await;
    let (written, names) = (TempDir::new(), [DB_FILE_NAME.to_owned(), format!("{DB_FILE_NAME}-wal")]);
    fs::copy(dir.join(DB_FILE_NAME), written.join(DB_FILE_NAME)).unwrap();
    let writer = Connection::open(written.join(DB_FILE_NAME)).unwrap();
    writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; INSERT INTO vault_meta VALUES ('late', x'00')").unwrap();
    for name in &names {
        fs::write(dir.join(name), fs::read(written.join(name)).unwrap()).unwrap();
        fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o600)).unwrap();
    }

    let replaced = restore_backup(dir.path(), COPY).unwrap().unwrap();

    assert!(!dir.join(BACKUPS_DIR).join(&replaced).join(&names[1]).exists());
    assert_eq!(rows(&copy_of(dir.path(), &replaced)), ["from go", "from rust", "late"]);
    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go"]);
}

/// With no database to replace, the record alone says that a restore was stopped: the next start
/// finishes one whose copy took the name, and drops one whose copy did not.
#[tokio::test]
async fn a_stopped_restore_without_a_database_is_finished_or_dropped() {
    for (stop, accepted) in [(Step::Cleared, "after"), (Step::Renamed, "before")] {
        let (dir, ids) = written_by_both().await;
        fs::remove_file(dir.join(DB_FILE_NAME)).unwrap();
        restore_stopping(dir.path(), COPY, &|step| step == stop).unwrap_err();
        assert!(restore_unfinished(dir.path()), "{stop:?}");

        rust_start(dir.path(), &ids, "SELECT 1").await;

        assert_eq!(fs::read_to_string(dir.join("workspaces/w1/accepted.toml")).unwrap(), accepted, "{stop:?}");
        assert!(!restore_unfinished(dir.path()), "{stop:?}");
        assert!(kept(dir.path()).is_empty(), "{stop:?}");
    }
}

#[tokio::test]
async fn a_restore_removes_what_an_earlier_one_left() {
    let (dir, _) = written_by_both().await;
    for name in [format!("{DB_FILE_NAME}.restoring"), format!("{DB_FILE_NAME}.restoring-journal")] {
        private_file(&dir.join(&name), "half done");
    }
    private_file(&dir.join(BACKUPS_DIR).join(".partial").join(DB_FILE_NAME), "half done");

    restore_backup(dir.path(), COPY).unwrap();

    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go"]);
    assert!(!dir.join(&format!("{DB_FILE_NAME}.restoring-journal")).exists());
}

#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn what_is_not_a_whole_fugue_database_is_not_restored() {
    let (dir, _) = written_by_both().await;
    let put = |name: &str| {
        let at = dir.join(BACKUPS_DIR).join(name);
        fs::DirBuilder::new().mode(0o700).create(&at).unwrap();
        at.join(DB_FILE_NAME)
    };
    private_file(&put("pre-rust-000002-empty"), "");
    Connection::open(put("pre-rust-000003-foreign")).unwrap().execute_batch("CREATE TABLE notes (body TEXT)").unwrap();
    let unowned = put("pre-rust-000004-unowned");
    fs::copy(copy_of(dir.path(), COPY), &unowned).unwrap();
    Connection::open(&unowned).unwrap().execute("DELETE FROM exec_host", []).unwrap();
    let half = put("pre-rust-000006-unmigrated");
    fs::copy(copy_of(dir.path(), COPY), &half).unwrap();
    Connection::open(&half).unwrap().execute_batch("DROP TABLE schema_migrations").unwrap();
    let torn = put("pre-rust-000005-torn");
    fs::copy(copy_of(dir.path(), COPY), &torn).unwrap();
    damage(&torn);
    let before = fs::read(dir.join(DB_FILE_NAME)).unwrap();

    let names = ["000002-empty", "000003-foreign", "000004-unowned", "000005-torn", "000006-unmigrated"];
    for name in names.map(|name| format!("pre-rust-{name}")) {
        let refused = restore_backup(dir.path(), &name).unwrap_err();
        assert_ne!(refused.code(), Code::NotFound, "{name}: {refused}");
        assert_eq!(fs::read(dir.join(DB_FILE_NAME)).unwrap(), before, "{name}");
    }
    assert!(kept(dir.path()).is_empty());
}

#[tokio::test]
async fn a_missing_data_directory_is_not_made() {
    let dir = TempDir::new();
    let missing = dir.join("mistyped");

    assert!(list_backups(&missing).unwrap().is_empty());
    assert_eq!(restore_backup(&missing, COPY).unwrap_err().code(), Code::NotFound);

    assert!(!missing.exists());
}

#[tokio::test]
async fn a_database_that_cannot_be_read_is_still_kept_whole() {
    let (dir, _) = written_by_both().await;
    fs::write(dir.join(DB_FILE_NAME), "no longer a database").unwrap();
    private_file(&dir.join(&format!("{DB_FILE_NAME}-wal")), "its log");

    let replaced = restore_backup(dir.path(), COPY).unwrap().unwrap();

    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go"]);
    let kept_at = dir.join(BACKUPS_DIR).join(replaced);
    assert_eq!(fs::read_to_string(kept_at.join(DB_FILE_NAME)).unwrap(), "no longer a database");
    assert!(!dir.join(&format!("{DB_FILE_NAME}-wal")).exists());
}

/// Stopped just before the rename, the database gets back what was beside it and loses its second
/// name, also when that was a journal SQLite has nothing to do with.
#[tokio::test]
async fn a_restore_stopped_before_the_rename_leaves_one_name_of_the_database() {
    let (dir, ids) = written_by_both().await;
    let journal = dir.join(&format!("{DB_FILE_NAME}-journal"));
    private_file(&journal, "");
    restore_stopping(dir.path(), COPY, &|step| step == Step::Cleared).unwrap_err();
    assert!(!journal.exists());

    rust_start(dir.path(), &ids, "SELECT 1").await;

    assert_eq!(fs::metadata(dir.join(DB_FILE_NAME)).unwrap().nlink(), 1);
    assert!(kept(dir.path()).is_empty());
}

/// A host that ran between the stopped restore and its end may have accepted a configuration.
#[tokio::test]
async fn finishing_a_restore_leaves_what_a_host_accepted_since() {
    let (dir, ids) = written_by_both().await;
    let accepted = dir.join("workspaces/w1/accepted.toml");
    restore_stopping(dir.path(), COPY, &|step| step == Step::Renamed).unwrap_err();
    go_start(dir.path(), "go-2", "SELECT 1");
    private_file(&accepted, "accepted since");

    rust_start(dir.path(), &ids, "SELECT 1").await;

    assert_eq!(fs::read_to_string(&accepted).unwrap(), "accepted since");
    assert_eq!(kept(dir.path()).len(), 1);
}

/// A restore that fails, here on a configuration too large to keep, is cleaned up before it
/// returns.
#[tokio::test]
async fn a_failed_restore_leaves_nothing_half_done() {
    let (dir, _) = written_by_both().await;
    private_file(&dir.join("workspaces/w1/accepted.toml"), &"x".repeat((4 << 20) + 1));

    let refused = restore_backup(dir.path(), COPY).unwrap_err();

    assert!(refused.to_string().contains("too large"), "{refused}");
    assert!(!dir.join(&format!("{DB_FILE_NAME}.restoring")).exists());
    assert!(!dir.join(BACKUPS_DIR).join(".replacing").exists());
    assert_eq!(fs::metadata(dir.join(DB_FILE_NAME)).unwrap().nlink(), 1);
    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go", "from rust"]);
}

#[tokio::test]
async fn a_restore_needs_room_for_the_copy_it_puts_back() {
    let (dir, _) = written_by_both().await;

    let refused = restore_on(dir.path(), COPY, &|_| Ok(1 << 20)).unwrap_err();

    assert!(refused.to_string().contains("not enough free disk space"), "{refused}");
    assert!(kept(dir.path()).is_empty());
    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go", "from rust"]);
}

/// A journal a dead host left can only be played back by whoever has the database to itself.
/// Replacing the database while another program reads it would part the two for good.
#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn a_restore_is_refused_while_another_program_reads_the_database() {
    let (dir, _) = written_by_both().await;
    let (written, journal) = (TempDir::new(), format!("{DB_FILE_NAME}-journal"));
    fs::copy(dir.join(DB_FILE_NAME), written.join(DB_FILE_NAME)).unwrap();
    // As a host that died in a write leaves it: pages of the write are in the database, and what
    // they replaced is in the journal.
    let writer = Connection::open(written.join(DB_FILE_NAME)).unwrap();
    writer.execute_batch("PRAGMA cache_size=1; BEGIN; INSERT INTO vault_meta VALUES ('half', zeroblob(1000000))").unwrap();
    fs::write(dir.join(DB_FILE_NAME), fs::read(written.join(DB_FILE_NAME)).unwrap()).unwrap();
    let reader = Connection::open(dir.join(DB_FILE_NAME)).unwrap();
    reader.execute_batch("BEGIN; SELECT count(*) FROM sqlite_schema").unwrap();
    private_file(&dir.join(&journal), "");
    fs::write(dir.join(&journal), fs::read(written.join(&journal)).unwrap()).unwrap();

    let refused = restore_backup(dir.path(), COPY).unwrap_err();

    assert!(refused.to_string().contains("another program has the database open"), "{refused}");
    assert!(dir.join(&journal).exists());
    assert!(!dir.join(&format!("{DB_FILE_NAME}.restoring")).exists());
    assert!(kept(dir.path()).is_empty());

    drop(reader);
    let replaced = restore_backup(dir.path(), COPY).unwrap().unwrap();
    assert_eq!(rows(&copy_of(dir.path(), &replaced)), ["from go", "from rust"]);
    restore_backup(dir.path(), &replaced).unwrap();
}

/// A program in the middle of a write holds no lock a reader minds, and its journal is not one a
/// restore may take away.
#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn a_restore_is_refused_while_another_program_writes_the_database() {
    let (dir, _) = written_by_both().await;
    let writer = Connection::open(dir.join(DB_FILE_NAME)).unwrap();
    writer.execute_batch("BEGIN; INSERT INTO vault_meta VALUES ('theirs', x'00')").unwrap();

    let refused = restore_backup(dir.path(), COPY).unwrap_err();

    assert!(refused.to_string().contains("another program has the database open"), "{refused}");
    assert!(dir.join(&format!("{DB_FILE_NAME}-journal")).exists());
    writer.execute_batch("COMMIT").unwrap();
    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go", "from rust", "theirs"]);
}
