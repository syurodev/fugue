use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};

use fugue_platform::errcode::Code;

use super::{clock, mode, TempDir};
use crate::error::db_error;
use crate::migrate::{built_in, run};
use crate::{db, DirLock, DB_FILE_NAME};

#[test]
fn the_database_and_what_lies_beside_it_are_private() {
    let dir = TempDir::new();
    let lock = DirLock::acquire(dir.path()).unwrap();
    let mut conn = db::open(lock.dir(), |_| Ok(())).unwrap();
    run(&mut conn, &clock(), &built_in().unwrap()).unwrap();
    assert_eq!(mode(&dir.join(DB_FILE_NAME)), 0o600);

    let tx = conn.transaction().unwrap();
    tx.execute("INSERT INTO vault_meta (id, data) VALUES ('k', x'00')", []).unwrap();
    tx.commit().unwrap();
    for side in ["-wal", "-shm"] {
        assert_eq!(mode(&dir.join(&format!("{DB_FILE_NAME}{side}"))), 0o600, "{side}");
    }
    drop(conn);
    for side in ["-wal", "-shm", "-journal"] {
        assert!(!dir.join(&format!("{DB_FILE_NAME}{side}")).exists(), "{side}");
    }
}

/// What a host that died left beside the database is made private before SQLite takes it up.
#[test]
fn a_log_left_readable_by_others_is_restricted() {
    let dir = TempDir::new();
    let names = ["fugue.db-wal", "fugue.db-shm"];
    for name in names {
        fs::write(dir.join(name), b"").unwrap();
        fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o644)).unwrap();
    }
    let lock = DirLock::acquire(dir.path()).unwrap();
    db::open(lock.dir(), |_| {
        assert_eq!(names.map(|name| mode(&dir.join(name))), [0o600, 0o600]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_database_left_readable_by_others_is_restricted() {
    let dir = TempDir::new();
    fs::write(dir.join(DB_FILE_NAME), b"").unwrap();
    fs::set_permissions(dir.join(DB_FILE_NAME), fs::Permissions::from_mode(0o644)).unwrap();
    let lock = DirLock::acquire(dir.path()).unwrap();
    db::open(lock.dir(), |_| Ok(())).unwrap();
    assert_eq!(mode(&dir.join(DB_FILE_NAME)), 0o600);
}

#[test]
fn a_symlinked_database_or_journal_is_refused_and_its_target_left_alone() {
    for name in [DB_FILE_NAME, "fugue.db-journal", "fugue.db-wal", "fugue.db-shm"] {
        let dir = TempDir::new();
        let outside = TempDir::new();
        let target = outside.join("target");
        fs::write(&target, b"keep").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        symlink(&target, dir.join(name)).unwrap();

        let lock = DirLock::acquire(dir.path()).unwrap();
        assert_eq!(db::open(lock.dir(), |_| Ok(())).err().unwrap().code(), Code::FailedPrecondition, "{name}");
        assert_eq!(fs::read(&target).unwrap(), b"keep", "{name}");
        assert_eq!(mode(&target), 0o644, "{name}");
    }
}

#[test]
fn a_file_that_is_not_a_database_is_refused_without_its_content_in_the_error() {
    let dir = TempDir::new();
    fs::write(dir.join(DB_FILE_NAME), "row-content-sentinel".repeat(100)).unwrap();
    let lock = DirLock::acquire(dir.path()).unwrap();
    let err = db::open(lock.dir(), |_| Ok(())).err().unwrap();
    assert_eq!(err.code(), Code::Internal);
    assert!(!err.to_string().contains("sentinel"), "{err}");
}

#[test]
fn any_other_durability_setting_fails_closed() {
    let dir = TempDir::new();
    let lock = DirLock::acquire(dir.path()).unwrap();
    for (pragma, back) in [
        ("PRAGMA journal_mode=MEMORY", "PRAGMA journal_mode=WAL"),
        ("PRAGMA journal_mode=TRUNCATE", "PRAGMA journal_mode=DELETE"),
        ("PRAGMA synchronous=NORMAL", "PRAGMA synchronous=FULL"),
        ("PRAGMA foreign_keys=OFF", "PRAGMA foreign_keys=ON"),
        ("PRAGMA busy_timeout=1", "PRAGMA busy_timeout=5000"),
        ("PRAGMA secure_delete=OFF", "PRAGMA secure_delete=ON"),
    ] {
        let conn = db::open(lock.dir(), |_| Ok(())).unwrap();
        conn.execute_batch(pragma).unwrap();
        assert_eq!(db::verify(&conn).unwrap_err().code(), Code::FailedPrecondition, "{pragma}");
        conn.execute_batch(back).unwrap();
        db::verify(&conn).unwrap();
    }
}

// A connection of its own, to see the database as another program would.
#[allow(clippy::disallowed_methods)]
#[test]
fn an_error_of_the_driver_keeps_only_the_result_code() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE t (v TEXT UNIQUE); INSERT INTO t VALUES ('row-sentinel')").unwrap();
    for statement in ["INSERT INTO t VALUES ('row-sentinel')", "SELECT 'sql-sentinel' FROM", "SELECT * FROM \"sql-sentinel\""] {
        let err = db_error("run a statement", conn.execute_batch(statement).unwrap_err());
        let text = format!("{err} {err:?}");
        assert!(!text.contains("sentinel") && text.contains("sqlite result code"), "{text}");
    }
}

#[test]
fn a_directory_in_the_place_of_a_file_is_refused() {
    for name in [DB_FILE_NAME, "fugue.db-journal", "fugue.db-wal", "fugue.db-shm"] {
        let dir = TempDir::new();
        let lock = DirLock::acquire(dir.path()).unwrap();
        fs::create_dir(dir.join(name)).unwrap();
        assert_eq!(db::open(lock.dir(), |_| Ok(())).err().unwrap().code(), Code::FailedPrecondition, "{name}");
    }
}

#[test]
fn a_directory_swapped_after_the_lock_is_refused() {
    let base = TempDir::new();
    let (dir, moved) = (base.join("data"), base.join("moved"));
    let lock = DirLock::acquire(&dir).unwrap();
    fs::rename(&dir, &moved).unwrap();
    // What SQLite reaches by path is now another database than the one checked.
    let other = DirLock::acquire(&dir).unwrap();
    db::open(other.dir(), |_| Ok(())).unwrap();

    let err = db::open(lock.dir(), |_| Ok(())).err().unwrap();
    assert!(err.code() == Code::FailedPrecondition && err.to_string().contains("replaced"), "{err}");
}

/// A scratch database reaches no file: nothing can be attached to it.
#[test]
fn a_scratch_database_attaches_nothing() {
    let dir = TempDir::new();
    let conn = crate::scratch().unwrap();
    let file = dir.join("other.db");
    let attached = conn.execute("ATTACH DATABASE ?1 AS other", [file.to_str().unwrap()]);
    assert!(attached.is_err() && !file.exists(), "{attached:?}");
}
