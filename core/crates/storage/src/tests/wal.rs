//! The write-ahead log: converting to it, doing without it, what a stop and a kill leave, what a
//! removal leaves, and going back to a host that knows only the rollback journal.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use fugue_platform::errcode::Code;
use fugue_platform::ids::Sequence;
use rusqlite::Connection;

use super::backup::{rows, rust_start, LONG};
use super::{clock, TempDir};
use crate::{db, db_error, erase_log, DirLock, Store, DB_FILE_NAME};

const MARKER: &[u8] = b"marker-of-what-was-removed";

fn beside(dir: &Path, side: &str) -> std::path::PathBuf {
    dir.join(format!("{DB_FILE_NAME}{side}"))
}

fn journal_mode(conn: &Connection) -> String {
    conn.query_row("PRAGMA journal_mode", [], |row| row.get(0)).unwrap()
}

#[allow(clippy::disallowed_methods)]
fn other_program(dir: &Path) -> Connection {
    Connection::open(dir.join(DB_FILE_NAME)).unwrap()
}

/// Whether any file of the database holds [`MARKER`].
fn holds_marker(dir: &Path) -> bool {
    ["", "-wal"].iter().filter_map(|side| fs::read(beside(dir, side)).ok()).any(|bytes| bytes.windows(MARKER.len()).any(|at| at == MARKER))
}

/// The directory of a host that was killed with `late` committed and only in the log.
async fn killed_with_a_log(ids: &Sequence) -> TempDir {
    let (written, dir) = (TempDir::new(), TempDir::new());
    rust_start(written.path(), ids, "SELECT 1").await;
    let writer = other_program(written.path());
    writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; INSERT INTO vault_meta VALUES ('late', x'00')").unwrap();
    // While the writer is open: its close would fold the log into the database.
    for side in ["", "-wal"] {
        fs::copy(beside(written.path(), side), beside(dir.path(), side)).unwrap();
        fs::set_permissions(beside(dir.path(), side), fs::Permissions::from_mode(0o600)).unwrap();
    }
    dir
}

#[test]
#[allow(clippy::disallowed_methods)]
fn a_database_on_the_rollback_journal_is_converted() {
    let dir = TempDir::new();
    other_program(dir.path()).execute_batch("CREATE TABLE t (x); INSERT INTO t VALUES (1)").unwrap();
    let lock = DirLock::acquire(dir.path()).unwrap();

    let conn = db::open(lock.dir(), |_| Ok(())).unwrap();

    assert_eq!(journal_mode(&conn), "wal");
    assert_eq!(conn.query_row("PRAGMA synchronous", [], |row| row.get::<_, i64>(0)).unwrap(), 2);
    assert_eq!(conn.query_row("SELECT count(*) FROM t", [], |row| row.get::<_, i64>(0)).unwrap(), 1);
}

/// A program that reads the database keeps it from being converted: the host opens it as it is,
/// and converts it at a later start.
#[test]
#[allow(clippy::disallowed_methods)]
fn a_database_another_program_holds_stays_on_the_rollback_journal() {
    let dir = TempDir::new();
    other_program(dir.path()).execute_batch("CREATE TABLE t (x)").unwrap();
    let reader = other_program(dir.path());
    reader.execute_batch("BEGIN; SELECT count(*) FROM sqlite_schema").unwrap();
    let lock = DirLock::acquire(dir.path()).unwrap();

    let conn = db::open(lock.dir(), |_| Ok(())).unwrap();
    assert!(db::rolls_back(&conn));
    reader.execute_batch("COMMIT").unwrap();
    // No lock is left that keeps others out: the host did not stay in the exclusive mode.
    reader.execute_batch("INSERT INTO t VALUES (1)").unwrap();
    drop((conn, reader));

    let conn = db::open(lock.dir(), |_| Ok(())).unwrap();
    assert_eq!(journal_mode(&conn), "wal");
}

#[tokio::test]
async fn a_stop_leaves_the_database_alone_in_the_directory() {
    let dir = TempDir::new();
    rust_start(dir.path(), &Sequence::new("rust"), "INSERT INTO vault_meta VALUES ('a', x'00')").await;
    for side in ["-wal", "-shm", "-journal"] {
        assert!(!beside(dir.path(), side).exists(), "{side}");
    }
}

/// SQLite removes the log only as the last connection closes, so the stop empties it itself.
#[tokio::test]
async fn a_stop_empties_the_log_another_program_keeps() {
    let dir = TempDir::new();
    let store = Store::open(dir.path(), &clock(), &Sequence::new("rust")).unwrap();
    store.call(|_| Ok(())).await.unwrap();
    let other = other_program(dir.path());
    other.query_row("SELECT count(*) FROM vault_meta", [], |_| Ok(())).unwrap();
    store.call(|conn| conn.execute("INSERT INTO vault_meta VALUES ('a', x'00')", []).map_err(|e| db_error("insert", e))).await.unwrap();
    assert!(fs::metadata(beside(dir.path(), "-wal")).unwrap().len() > 0);

    store.close(LONG).await.unwrap();

    assert_eq!(fs::metadata(beside(dir.path(), "-wal")).unwrap().len(), 0);
}

#[tokio::test]
async fn a_start_takes_in_the_log_a_killed_host_left_and_empties_it() {
    let ids = Sequence::new("rust");
    let dir = killed_with_a_log(&ids).await;

    let store = Store::open(dir.path(), &clock(), &ids).unwrap();
    store.call(|_| Ok(())).await.unwrap();
    // The start wrote its incarnation after the copy, so the log was emptied and may hold only that.
    let late = store.call(|conn| {
        conn.query_row("SELECT count(*) FROM vault_meta WHERE id = 'late'", [], |row| row.get::<_, i64>(0)).map_err(|e| db_error("read", e))
    });
    assert_eq!(late.await.unwrap(), 1);
    assert_eq!(fs::metadata(beside(dir.path(), "-wal")).unwrap().len(), 0);
    store.close(LONG).await.unwrap();
}

#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn what_is_removed_leaves_the_log_once_no_other_program_reads() {
    let dir = TempDir::new();
    let store = Store::open(dir.path(), &clock(), &Sequence::new("rust")).unwrap();
    store
        .call(|conn| conn.execute("INSERT INTO vault_meta VALUES ('secret', ?1)", [MARKER]).map_err(|e| db_error("insert", e)))
        .await
        .unwrap();
    let reader = other_program(dir.path());
    reader.execute_batch("BEGIN; SELECT count(*) FROM vault_meta").unwrap();

    let not_done = store
        .call(|conn| {
            conn.execute_batch("DELETE FROM vault_meta WHERE id = 'secret'").map_err(|e| db_error("delete", e))?;
            // The wait for the reader is brief, and there is none while the log is already owed.
            let started = Instant::now();
            let first = erase_log(conn);
            let again = erase_log(conn);
            assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
            assert!(again.is_err());
            first
        })
        .await
        .unwrap_err();
    assert_eq!(not_done.code(), Code::Unavailable);
    assert!(holds_marker(dir.path()));

    drop(reader);
    // Not tried again at once.
    store.call(|_| Ok(())).await.unwrap();
    store.call(|_| Ok(())).await.unwrap();
    assert!(holds_marker(dir.path()));
    std::thread::sleep(db::RETRY_EVERY);
    // Tried again after this call, and seen by the next one.
    store.call(|_| Ok(())).await.unwrap();
    store.call(|_| Ok(())).await.unwrap();

    assert!(!holds_marker(dir.path()));
    store.close(LONG).await.unwrap();
}

/// An earlier Rust host, and the Go host, set the rollback journal as they open.
#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn a_host_that_knows_only_the_rollback_journal_opens_the_data_afterwards() {
    let ids = Sequence::new("rust");
    let stopped = TempDir::new();
    rust_start(stopped.path(), &ids, "INSERT INTO vault_meta VALUES ('late', x'00')").await;
    let killed = killed_with_a_log(&ids).await;

    for dir in [stopped, killed] {
        let older = other_program(dir.path());
        older.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;").unwrap();
        assert_eq!(journal_mode(&older), "delete");
        older.execute_batch("INSERT INTO vault_meta VALUES ('older', x'00')").unwrap();
        drop(older);
        assert_eq!(rows(&beside(dir.path(), "")), ["late", "older"]);
        assert!(!beside(dir.path(), "-wal").exists());
    }
}
