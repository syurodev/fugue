use std::fs;
use std::os::unix::fs::{symlink, DirBuilderExt, FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::ids::Sequence;
use rusqlite::Connection;

use super::{clock, mode, TempDir};
use crate::backup::{before_first_write, verify_copy, Surroundings};
use crate::{db_error, list_backups, DirLock, Store, BACKUPS_DIR, DB_FILE_NAME};

pub(super) const LONG: Duration = Duration::from_secs(30);

/// One start of a Rust host that runs `sql` and stops.
pub(super) async fn rust_start(dir: &Path, ids: &Sequence, sql: &'static str) {
    let store = Store::open(dir, &clock(), ids).unwrap();
    store.call(move |db| db.execute_batch(sql).map_err(|err| db_error("run", err))).await.unwrap();
    store.close(LONG).await.unwrap();
}

/// The database as another host, the Go one, leaves it: a new incarnation and what `sql` wrote.
#[allow(clippy::disallowed_methods)]
pub(super) fn go_start(dir: &Path, incarnation: &str, sql: &str) {
    let db = Connection::open(dir.join(DB_FILE_NAME)).unwrap();
    // As the Go host opens it.
    db.execute_batch("PRAGMA journal_mode=DELETE").unwrap();
    db.execute("UPDATE exec_host SET incarnation_id = ?1, lock_generation = lock_generation + 1", [incarnation]).unwrap();
    db.execute_batch(sql).unwrap();
}

/// The ids in `vault_meta`, a table to mark the states of a database with.
#[allow(clippy::disallowed_methods)]
pub(super) fn rows(database: &Path) -> Vec<String> {
    let db = Connection::open(database).unwrap();
    let mut read = db.prepare("SELECT id FROM vault_meta ORDER BY id").unwrap();
    let rows = read.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

pub(super) fn copies(dir: &Path) -> Vec<String> {
    list_backups(dir).unwrap().into_iter().map(|backup| backup.name).collect()
}

/// Overwrites the page the table `vault_meta` starts on: the file still opens, and what reads the
/// table through finds it damaged.
#[allow(clippy::disallowed_methods)]
pub(super) fn damage(database: &Path) {
    let db = Connection::open(database).unwrap();
    db.execute("INSERT INTO vault_meta VALUES ('to damage', x'00')", []).unwrap();
    let number = |sql: &str| u64::try_from(db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap()).unwrap();
    let page = number("PRAGMA page_size");
    let root = number("SELECT rootpage FROM sqlite_schema WHERE name = 'vault_meta'");
    drop(db);
    let file = fs::OpenOptions::new().write(true).open(database).unwrap();
    file.write_all_at(&vec![0xAB; usize::try_from(page).unwrap()], (root - 1) * page).unwrap();
}

pub(super) fn copy_of(dir: &Path, name: &str) -> PathBuf {
    dir.join(BACKUPS_DIR).join(name).join(DB_FILE_NAME)
}

pub(super) fn private_file(path: &Path, content: &str) {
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
async fn a_copy_that_does_not_read_through_refuses_the_start() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    go_start(dir.path(), "go-1", "SELECT 1");
    damage(&dir.join(DB_FILE_NAME));

    let refused = Store::open(dir.path(), &clock(), &ids).err().unwrap();

    assert!(refused.to_string().contains("damaged"), "{refused}");
    assert!(copies(dir.path()).is_empty());
}

#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn a_copy_that_holds_another_state_is_refused() {
    let (dir, other) = (TempDir::new(), TempDir::new());
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    rust_start(other.path(), &ids, "SELECT 1").await;
    // The copy is opened without following links, and macOS keeps its temporary directory behind one.
    let real = |dir: &TempDir| dir.path().canonicalize().unwrap().join(DB_FILE_NAME);
    let (own, others) = (real(&dir), real(&other));
    let source = Connection::open(&own).unwrap();

    verify_copy(&source, &own).unwrap();
    let refused = verify_copy(&source, &others).unwrap_err();

    assert!(refused.to_string().contains("does not hold"), "{refused}");
}

#[tokio::test]
async fn what_a_stopped_copy_or_restore_left_is_removed_at_start() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    let left = [
        format!("{BACKUPS_DIR}/.partial/{DB_FILE_NAME}"),
        format!("{DB_FILE_NAME}.restoring"),
        format!("{DB_FILE_NAME}.restoring-journal"),
    ];
    for round in ["no copy is due", "a copy is due"] {
        for name in &left {
            private_file(&dir.join(name), "half done");
        }
        rust_start(dir.path(), &ids, "SELECT 1").await;
        for name in &left {
            assert!(!dir.join(name).exists(), "{round}: {name}");
        }
        go_start(dir.path(), "go-1", "SELECT 1");
    }
}

/// The copy comes before the settings and the migrations: what is run before the first write
/// finds the database as it was left, here still in write-ahead mode.
#[test]
#[allow(clippy::disallowed_methods)]
fn what_comes_before_the_first_write_sees_the_database_unchanged() {
    let dir = TempDir::new();
    let database = dir.join(DB_FILE_NAME);
    private_file(&database, "");
    Connection::open(&database).unwrap().execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t (x)").unwrap();
    let lock = DirLock::acquire(dir.path()).unwrap();
    let mode = Mutex::new(String::new());

    crate::db::open(lock.dir(), |db| {
        *mode.lock().unwrap() = db.query_row("PRAGMA journal_mode", [], |row| row.get(0)).unwrap();
        Ok(())
    })
    .unwrap();

    assert_eq!(*mode.lock().unwrap(), "wal");
}

/// By number, not by name: the first copy and the two newest stay.
#[tokio::test]
async fn which_copies_are_kept_follows_their_numbers() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    for name in ["pre-rust-10-b", "pre-rust-2-a", "pre-rust-9-c", "pre-rust-5-d"] {
        fs::DirBuilder::new().mode(0o700).create(dir.join(BACKUPS_DIR).join(name)).unwrap();
    }
    go_start(dir.path(), "go-1", "SELECT 1");
    rust_start(dir.path(), &ids, "SELECT 1").await;

    assert_eq!(copies(dir.path()), ["pre-rust-2-a", "pre-rust-10-b", "pre-rust-000011-go-1"]);
}

#[tokio::test]
async fn a_copy_is_announced_and_needs_room_on_the_disk() {
    let dir = TempDir::new();
    let ids = Sequence::new("rust");
    rust_start(dir.path(), &ids, "SELECT 1").await;
    go_start(dir.path(), "go-1", "SELECT 1");
    let said = Mutex::new(Vec::new());
    let say = |line: &str| said.lock().unwrap().push(line.to_owned());

    let lock = DirLock::acquire(dir.path()).unwrap();
    let full = Surroundings { say: &say, free: &|_| Ok(1 << 20) };
    let opened = crate::db::open(lock.dir(), |db| before_first_write(lock.dir(), db, "rust-9", &full));
    let refused = opened.err().unwrap().to_string();
    assert!(refused.contains("not enough free disk space: the copy needs") && refused.contains("1 MB are free"), "{refused}");
    assert!(said.lock().unwrap().is_empty());
    assert!(copies(dir.path()).is_empty());

    let roomy = Surroundings { say: &say, free: &|_| Ok(1 << 40) };
    crate::db::open(lock.dir(), |db| before_first_write(lock.dir(), db, "rust-9", &roomy)).unwrap();
    assert_eq!(*said.lock().unwrap(), ["copying the database before the first start, 1 MB", "the database is copied"]);
    assert_eq!(copies(dir.path()), ["pre-rust-000001-go-1"]);
}
