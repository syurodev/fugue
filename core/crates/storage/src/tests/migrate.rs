use std::fs;
use std::path::Path;

use fugue_platform::errcode::{Code, Error};

use super::{clock, ids, TempDir};
use crate::migrate::{built_in, parse, run, validate, Migration};
use crate::{db, DirLock, SchemaUnsupported, Store};

fn is_unsupported(err: &Error) -> bool {
    std::error::Error::source(err).is_some_and(|cause| cause.is::<SchemaUnsupported>())
}

#[test]
fn every_file_of_the_go_hosts_directory_is_embedded() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../internal/storage/migrations");
    let mut files: Vec<String> = fs::read_dir(source).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    files.sort();
    let embedded = built_in().unwrap();
    assert_eq!(embedded.len(), files.len());
    for (file, migration) in files.iter().zip(&embedded) {
        assert!(file.ends_with(&format!("_{}.sql", migration.name)), "{file}");
    }
}

#[test]
fn migrating_again_changes_nothing() {
    let dir = TempDir::new();
    let lock = DirLock::acquire(dir.path()).unwrap();
    let mut conn = db::open(lock.dir(), |_| Ok(())).unwrap();
    let migrations = built_in().unwrap();
    run(&mut conn, &clock(), &migrations).unwrap();
    run(&mut conn, &clock(), &migrations).unwrap();
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| row.get(0)).unwrap();
    assert_eq!(usize::try_from(count).unwrap(), migrations.len());
}

fn migration(version: u32, name: &'static str, sql: &'static str) -> Migration<'static> {
    Migration { version, name, sql }
}

#[test]
fn a_list_that_is_not_contiguous_named_and_non_empty_is_refused() {
    let noop = "SELECT 1;";
    let cases: [Vec<Migration<'_>>; 5] = [
        vec![],
        vec![migration(1, "a", noop), migration(1, "b", noop)],
        vec![migration(1, "a", noop), migration(3, "c", noop)],
        vec![migration(1, "", noop)],
        vec![migration(1, "a", "")],
    ];
    for mut list in cases {
        assert_eq!(validate(&mut list).unwrap_err().code(), Code::InvalidArgument, "{list:?}");
    }
    assert_eq!(parse("0007_a_name", " SELECT 1; ").unwrap(), migration(7, "a_name", "SELECT 1;"));
    for stem in ["0001", "0000_zero", "x_name", "-1_name"] {
        assert_eq!(parse(stem, noop).unwrap_err().code(), Code::InvalidArgument, "{stem}");
    }
}

#[test]
fn a_different_or_newer_schema_is_refused() {
    let dir = TempDir::new();
    let lock = DirLock::acquire(dir.path()).unwrap();
    let mut conn = db::open(lock.dir(), |_| Ok(())).unwrap();
    let known = built_in().unwrap();
    run(&mut conn, &clock(), &known).unwrap();

    let renamed = [migration(1, "different_name", known[0].sql)];
    let err = run(&mut conn, &clock(), &renamed).unwrap_err();
    assert!(err.code() == Code::FailedPrecondition && is_unsupported(&err), "{err}");

    let mut other = known.clone();
    other[1].name = "different_name";
    conn.execute("UPDATE schema_migrations SET name = 'row-sentinel' WHERE version = 2", []).unwrap();
    let err = run(&mut conn, &clock(), &other).unwrap_err();
    assert!(is_unsupported(&err) && !err.to_string().contains("sentinel"), "{err}");

    let older = run(&mut conn, &clock(), &known[..known.len() - 1]).unwrap_err();
    assert!(older.code() == Code::FailedPrecondition && is_unsupported(&older), "{older}");
}

#[test]
fn a_failing_migration_leaves_nothing_behind_and_its_statements_out_of_the_error() {
    let dir = TempDir::new();
    let lock = DirLock::acquire(dir.path()).unwrap();
    let mut conn = db::open(lock.dir(), |_| Ok(())).unwrap();
    let mut list = built_in().unwrap();
    run(&mut conn, &clock(), &list).unwrap();
    let next = u32::try_from(list.len()).unwrap() + 1;
    list.push(migration(next, "broken", "CREATE TABLE half_done (v); NOT VALID sql_sentinel;"));

    let err = run(&mut conn, &clock(), &list).unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(!err.to_string().contains("sentinel"), "{err}");
    let left: i64 = conn
        .query_row("SELECT (SELECT COUNT(*) FROM sqlite_master WHERE name = 'half_done') + (SELECT COUNT(*) FROM schema_migrations WHERE version = ?1)", [next], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

// A connection of its own, to see the database as another program would.
#[allow(clippy::disallowed_methods)]
#[tokio::test]
async fn opening_a_newer_database_records_no_incarnation() {
    let dir = TempDir::new();
    let store = Store::open(dir.path(), &clock(), &ids()).unwrap();
    store
        .call(|conn| {
            conn.execute("INSERT INTO schema_migrations (version, name, applied_at) VALUES (999, 'future', '')", []).unwrap();
            Ok(())
        })
        .await
        .unwrap();
    store.close(std::time::Duration::from_secs(10)).await.unwrap();

    let err = Store::open(dir.path(), &clock(), &ids()).err().unwrap();
    assert!(err.code() == Code::FailedPrecondition && is_unsupported(&err), "{err}");
    let conn = rusqlite::Connection::open(dir.join(crate::DB_FILE_NAME)).unwrap();
    let generation: i64 = conn.query_row("SELECT lock_generation FROM exec_host", [], |row| row.get(0)).unwrap();
    assert_eq!(generation, 1);
}

#[test]
fn a_new_database_says_in_rfc3339_when_each_migration_was_applied() {
    let dir = TempDir::new();
    let lock = DirLock::acquire(dir.path()).unwrap();
    let mut conn = db::open(lock.dir(), |_| Ok(())).unwrap();
    run(&mut conn, &clock(), &built_in().unwrap()).unwrap();
    let mut statement = conn.prepare("SELECT applied_at FROM schema_migrations").unwrap();
    let times: Vec<String> = statement.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
    assert!(!times.is_empty());
    for time in times {
        assert_eq!(time, "2026-11-02T10:00:00Z");
    }
}
