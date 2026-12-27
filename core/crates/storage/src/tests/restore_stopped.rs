//! A restore that was stopped, as the next start finds it.

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use rusqlite::Connection;

use super::backup::{rows, rust_start};
use super::restore::{kept, written_by_both, COPY};
use super::{clock, TempDir};
use crate::backup::{restore_stopping, Step};
use crate::{restore_backup, restore_unfinished, Store, BACKUPS_DIR, DB_FILE_NAME};

/// With no database to replace, the record alone says that a restore was stopped: the next start
/// finishes one whose copy took the name, and drops one whose copy did not.
#[tokio::test]
async fn a_stopped_restore_without_a_database_is_finished_or_dropped() {
    for (stop, accepted) in [(Step::Cleared, "after"), (Step::Renamed, "before")] {
        let (dir, ids) = written_by_both().await;
        fs::remove_file(dir.join(DB_FILE_NAME)).unwrap();
        restore_stopping(dir.path(), COPY, &|step| step == stop).unwrap_err();
        assert!(restore_unfinished(dir.path()), "{stop:?}");

        let said = RefCell::new(Vec::new());
        let say = |line: &str| said.borrow_mut().push(line.to_owned());
        let store = Store::open_saying(dir.path(), &clock(), &ids, &say).unwrap();
        store.close(super::backup::LONG).await.unwrap();

        assert_eq!(fs::read_to_string(dir.join("workspaces/w1/accepted.toml")).unwrap(), accepted, "{stop:?}");
        assert!(!restore_unfinished(dir.path()), "{stop:?}");
        // Only the one that is dropped is told of: the other one is finished.
        let dropped = said.borrow().iter().filter(|line| line.contains("did not finish")).count();
        assert_eq!(dropped, usize::from(stop == Step::Cleared), "{stop:?} {:?}", said.borrow());
        assert!(kept(dir.path()).is_empty(), "{stop:?}");
    }
}

/// A comparison that fails once costs nothing: the record stays, and the next start finishes the
/// restore.
#[tokio::test]
async fn a_restore_that_cannot_be_told_apart_is_finished_by_a_later_start() {
    let (dir, ids) = written_by_both().await;
    restore_stopping(dir.path(), COPY, &|step| step == Step::Renamed).unwrap_err();
    let copy = dir.join(BACKUPS_DIR).join(COPY).join(DB_FILE_NAME);
    let mode = |mode| fs::set_permissions(&copy, fs::Permissions::from_mode(mode)).unwrap();

    mode(0o000);
    let refused = Store::open(dir.path(), &clock(), &ids).err();
    mode(0o600);

    assert!(refused.is_some_and(|err| err.to_string().contains(COPY)), "the start went on");
    assert!(restore_unfinished(dir.path()));
    rust_start(dir.path(), &ids, "SELECT 1").await;
    assert_eq!(fs::read_to_string(dir.join("workspaces/w1/accepted.toml")).unwrap(), "before");
    assert!(!restore_unfinished(dir.path()));
}

/// A record must not keep the user from restoring over a database that cannot be read.
#[tokio::test]
async fn a_restore_is_not_kept_from_a_database_that_cannot_be_compared() {
    let (dir, ids) = written_by_both().await;
    restore_stopping(dir.path(), COPY, &|step| step == Step::Renamed).unwrap_err();
    fs::write(dir.join(DB_FILE_NAME), "SQLite format 3\0 and then nothing a database has").unwrap();
    assert!(Store::open(dir.path(), &clock(), &ids).is_err());

    restore_backup(dir.path(), COPY).unwrap();

    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go"]);
    assert_eq!(fs::read_to_string(dir.join("workspaces/w1/accepted.toml")).unwrap(), "before");
    assert!(!restore_unfinished(dir.path()));
}

/// A host that died while it wrote leaves a journal that only a writer can finish: it must not
/// keep a later start from going on.
#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn a_journal_left_beside_the_restored_database_does_not_refuse_the_start() {
    let (dir, ids) = written_by_both().await;
    restore_stopping(dir.path(), COPY, &|step| step == Step::Renamed).unwrap_err();
    let (written, names) = (TempDir::new(), [DB_FILE_NAME.to_owned(), format!("{DB_FILE_NAME}-journal")]);
    fs::copy(dir.join(DB_FILE_NAME), written.join(DB_FILE_NAME)).unwrap();
    let writer = Connection::open(written.join(DB_FILE_NAME)).unwrap();
    // A cache of one page, so that the file is written before the transaction ends.
    writer.execute_batch("PRAGMA cache_size=1; BEGIN; UPDATE vault_meta SET data = zeroblob(100000)").unwrap();
    for name in &names {
        fs::write(dir.join(name), fs::read(written.join(name)).unwrap()).unwrap();
        fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o600)).unwrap();
    }

    rust_start(dir.path(), &ids, "SELECT 1").await;

    assert!(!restore_unfinished(dir.path()));
    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go"]);
}
