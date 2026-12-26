use std::fs;
use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::ids::Sequence;
use rusqlite::Connection;

use super::{clock, mode, TempDir};
use crate::{db_error, list_backups, restore_backup, Store, BACKUPS_DIR, DB_FILE_NAME};

const LONG: Duration = Duration::from_secs(30);

/// One start of a Rust host that runs `sql` and stops.
async fn rust_start(dir: &Path, ids: &Sequence, sql: &'static str) {
    let store = Store::open(dir, &clock(), ids).unwrap();
    store.call(move |db| db.execute_batch(sql).map_err(|err| db_error("run", err))).await.unwrap();
    store.close(LONG).await.unwrap();
}

/// The database as another host, the Go one, leaves it: a new incarnation and what `sql` wrote.
#[allow(clippy::disallowed_methods)]
fn go_start(dir: &Path, incarnation: &str, sql: &str) {
    let db = Connection::open(dir.join(DB_FILE_NAME)).unwrap();
    db.execute("UPDATE exec_host SET incarnation_id = ?1, lock_generation = lock_generation + 1", [incarnation]).unwrap();
    db.execute_batch(sql).unwrap();
}

/// The ids in `vault_meta`, a table to mark the states of a database with.
#[allow(clippy::disallowed_methods)]
fn rows(database: &Path) -> Vec<String> {
    let db = Connection::open(database).unwrap();
    let mut read = db.prepare("SELECT id FROM vault_meta ORDER BY id").unwrap();
    let rows = read.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

fn copies(dir: &Path) -> Vec<String> {
    list_backups(dir).unwrap()
}

fn copy_of(dir: &Path, name: &str) -> PathBuf {
    dir.join(BACKUPS_DIR).join(name).join(DB_FILE_NAME)
}

fn private_file(path: &Path, content: &str) {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[tokio::test]
async fn a_directory_no_other_host_wrote_is_never_copied() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "INSERT INTO vault_meta VALUES ('a', x'00')").await;
    rust_start(dir.path(), &ids, "SELECT 1").await;
    assert!(copies(dir.path()).is_empty(), "{:?}", copies(dir.path()));
    assert_eq!(mode(&dir.join(BACKUPS_DIR)), 0o700);
}

#[tokio::test]
async fn what_the_go_host_wrote_is_copied_once_before_the_first_write() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    go_start(dir.path(), "go-1", "INSERT INTO vault_meta VALUES ('from go', x'00')");
    private_file(&dir.join("workspaces/w1/accepted.toml"), "name = \"one\"\n");
    // A link is not a copy Fugue wrote, and is not followed.
    private_file(&dir.join("elsewhere"), "not ours");
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join("workspaces/w2")).unwrap();
    symlink(dir.join("elsewhere"), dir.join("workspaces/w2/accepted.toml")).unwrap();

    rust_start(dir.path(), &ids, "INSERT INTO vault_meta VALUES ('from rust', x'00')").await;
    rust_start(dir.path(), &ids, "SELECT 1").await;

    assert_eq!(copies(dir.path()), ["pre-rust-000001-go-1"]);
    let copy = dir.join(BACKUPS_DIR).join("pre-rust-000001-go-1");
    assert_eq!(rows(&copy.join(DB_FILE_NAME)), ["from go"], "the state before the Rust host wrote");
    assert_eq!(fs::read_to_string(copy.join("workspaces/w1/accepted.toml")).unwrap(), "name = \"one\"\n");
    assert!(!copy.join("workspaces/w2").exists());
    assert_eq!((mode(&copy), mode(&copy.join(DB_FILE_NAME)), mode(&copy.join("workspaces/w1/accepted.toml"))), (0o700, 0o600, 0o600));
    assert!(!dir.join(BACKUPS_DIR).join(".partial").exists());
}

#[tokio::test]
async fn the_first_copy_and_the_two_newest_are_kept() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    for go in ["go-1", "go-2", "go-3", "go-4", "go-5"] {
        go_start(dir.path(), go, "SELECT 1");
        rust_start(dir.path(), &ids, "SELECT 1").await;
    }
    assert_eq!(copies(dir.path()), ["pre-rust-000001-go-1", "pre-rust-000004-go-4", "pre-rust-000005-go-5"]);
}

#[tokio::test]
async fn a_start_that_cannot_copy_is_refused_and_changes_nothing() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    go_start(dir.path(), "go-1", "SELECT 1");
    fs::remove_dir_all(dir.join(BACKUPS_DIR)).unwrap();
    let before = fs::read(dir.join(DB_FILE_NAME)).unwrap();

    // A file where the directory of the copies belongs, then a directory others can read.
    private_file(&dir.join(BACKUPS_DIR), "");
    let refused = Store::open(dir.path(), &clock(), &ids).err().unwrap();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused}");
    fs::remove_file(dir.join(BACKUPS_DIR)).unwrap();
    fs::DirBuilder::new().mode(0o700).create(dir.join(BACKUPS_DIR)).unwrap();
    fs::set_permissions(dir.join(BACKUPS_DIR), fs::Permissions::from_mode(0o755)).unwrap();
    let refused = Store::open(dir.path(), &clock(), &ids).err().unwrap();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused}");
    // The copy itself fails: an accepted copy too large to be one.
    fs::set_permissions(dir.join(BACKUPS_DIR), fs::Permissions::from_mode(0o700)).unwrap();
    private_file(&dir.join("workspaces/w1/accepted.toml"), &"#".repeat((4 << 20) + 1));
    let refused = Store::open(dir.path(), &clock(), &ids).err().unwrap();
    assert!(refused.to_string().contains("could not be backed up"), "{refused}");

    assert_eq!(fs::read(dir.join(DB_FILE_NAME)).unwrap(), before);
    assert!(copies(dir.path()).is_empty());
    assert!(!dir.join(BACKUPS_DIR).join(".partial").exists());
}

#[tokio::test]
async fn an_earlier_copy_of_the_same_state_is_used_only_when_it_checks_out() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    go_start(dir.path(), "go-1", "SELECT 1");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    // As after a start that stopped before it wrote its incarnation.
    go_start(dir.path(), "go-1", "SELECT 1");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    assert_eq!(copies(dir.path()), ["pre-rust-000001-go-1"]);

    go_start(dir.path(), "go-1", "SELECT 1");
    fs::write(copy_of(dir.path(), "pre-rust-000001-go-1"), "no longer a database").unwrap();
    assert!(Store::open(dir.path(), &clock(), &ids).is_err());
}

/// What is committed only in a write-ahead log is part of the database.
#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn the_copy_holds_what_a_write_ahead_log_holds() {
    let (written, dir) = (TempDir::new(), TempDir::new());
    let ids = Sequence::new("rust");
    rust_start(written.path(), &ids, "SELECT 1").await;
    go_start(written.path(), "go-1", "SELECT 1");
    let writer = Connection::open(written.join(DB_FILE_NAME)).unwrap();
    writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; INSERT INTO vault_meta VALUES ('late', x'00')").unwrap();
    // Both files while the writer is open: its close would fold the log into the database.
    for name in [DB_FILE_NAME.to_owned(), format!("{DB_FILE_NAME}-wal")] {
        fs::copy(written.join(&name), dir.join(&name)).unwrap();
        fs::set_permissions(dir.join(&name), fs::Permissions::from_mode(0o600)).unwrap();
    }

    rust_start(dir.path(), &ids, "SELECT 1").await;

    assert_eq!(rows(&copy_of(dir.path(), "pre-rust-000001-go-1")), ["late"]);
    assert!(!dir.join(BACKUPS_DIR).join("pre-rust-000001-go-1").join(format!("{DB_FILE_NAME}-wal")).exists());
}

#[tokio::test]
async fn a_restore_puts_the_copy_back_and_keeps_what_it_replaced() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    go_start(dir.path(), "go-1", "INSERT INTO vault_meta VALUES ('from go', x'00')");
    private_file(&dir.join("workspaces/w1/accepted.toml"), "before");
    let store = Store::open(dir.path(), &clock(), &ids).unwrap();
    store
        .call(|db| db.execute_batch("INSERT INTO vault_meta VALUES ('from rust', x'00')").map_err(|err| db_error("run", err)))
        .await
        .unwrap();
    private_file(&dir.join("workspaces/w1/accepted.toml"), "after");

    let held = restore_backup(dir.path(), "pre-rust-000001-go-1").unwrap_err();
    assert_eq!(held.code(), Code::FailedPrecondition, "a host runs: {held}");
    store.close(LONG).await.unwrap();
    for unknown in ["", "pre-rust-000002-go-1", "../backups/pre-rust-000001-go-1"] {
        assert_eq!(restore_backup(dir.path(), unknown).unwrap_err().code(), Code::NotFound, "{unknown}");
    }
    // A journal left by the host being left behind must not be played into the copy.
    private_file(&dir.join(&format!("{DB_FILE_NAME}-journal")), "stale");

    restore_backup(dir.path(), "pre-rust-000001-go-1").unwrap();

    assert!(!dir.join(&format!("{DB_FILE_NAME}-journal")).exists());
    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go"]);
    assert_eq!(mode(&dir.join(DB_FILE_NAME)), 0o600);
    assert_eq!(fs::read_to_string(dir.join("workspaces/w1/accepted.toml")).unwrap(), "before");
    let replaced = dir.join(BACKUPS_DIR).join("replaced-000001-by-restore");
    assert_eq!(fs::read_to_string(replaced.join(format!("{DB_FILE_NAME}-journal"))).unwrap(), "stale");
    assert_eq!(fs::read_to_string(replaced.join("workspaces/w1/accepted.toml")).unwrap(), "after");
    fs::remove_file(replaced.join(format!("{DB_FILE_NAME}-journal"))).unwrap();
    assert_eq!(rows(&replaced.join(DB_FILE_NAME)), ["from go", "from rust"]);
    for _ in 0..3 {
        restore_backup(dir.path(), "pre-rust-000001-go-1").unwrap();
    }
    let kept = fs::read_dir(dir.join(BACKUPS_DIR))
        .unwrap()
        .filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().starts_with("replaced-"))
        .count();
    assert_eq!(kept, 2);
}
