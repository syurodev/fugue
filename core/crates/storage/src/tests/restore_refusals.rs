//! A restore over what SQLite cannot read, and one whose accepted configurations cannot be put
//! back.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, FileExt, PermissionsExt};

use super::backup::{copy_of, private_file, rows, rust_start};
use super::clock;
use super::restore::{kept, written_by_both, COPY};
use crate::backup::{restore_stopping, Step};
use crate::{restore_backup, Store, BACKUPS_DIR, DB_FILE_NAME};

/// A file SQLite cannot read for a reason it does not call damage, here a schema format of no
/// version, is replaced when nothing beside it could be parted from it.
#[tokio::test]
async fn a_database_sqlite_cannot_read_is_restored_over_when_nothing_is_beside_it() {
    for format in [5, 255] {
        let (dir, _) = written_by_both().await;
        let database = dir.join(DB_FILE_NAME);
        let file = fs::OpenOptions::new().write(true).open(&database).unwrap();
        file.write_all_at(&[format], 47).unwrap();
        drop(file);
        let journal = dir.join(&format!("{DB_FILE_NAME}-journal"));
        private_file(&journal, "a journal of its own");
        restore_backup(dir.path(), COPY).unwrap_err();
        assert!(kept(dir.path()).is_empty(), "{format}");

        // An empty one holds nothing.
        private_file(&journal, "");
        let replaced = restore_backup(dir.path(), COPY).unwrap().unwrap();

        assert_eq!(rows(&database), ["from go"], "{format}");
        assert_eq!(fs::read(copy_of(dir.path(), &replaced)).unwrap()[47], format);
    }
}

#[tokio::test]
async fn configurations_that_cannot_be_put_back_stop_the_restore_before_it_changes_anything() {
    let (dir, _) = written_by_both().await;
    let workspace = dir.join("workspaces/w1");
    let set = |mode| fs::set_permissions(&workspace, fs::Permissions::from_mode(mode)).unwrap();
    set(0o500);

    let refused = restore_backup(dir.path(), COPY).unwrap_err();

    assert!(refused.to_string().contains("workspaces/w1"), "{refused}");
    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go", "from rust"]);
    assert!(!dir.join(BACKUPS_DIR).join(".replacing").exists());
    set(0o700);
    restore_backup(dir.path(), COPY).unwrap();

    let accepted = workspace.join("accepted.toml");
    fs::remove_file(&accepted).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&accepted).unwrap();
    let refused = restore_backup(dir.path(), COPY).unwrap_err();
    assert!(refused.to_string().contains("is a directory"), "{refused}");
}

/// What the check before cannot foresee: the failure says which database the directory has, and
/// the next start or restore finishes.
#[tokio::test]
async fn a_configuration_that_fails_after_the_rename_says_the_database_is_the_copy() {
    let (dir, ids) = written_by_both().await;
    let workspace = dir.join("workspaces/w1");
    let set = |mode| fs::set_permissions(&workspace, fs::Permissions::from_mode(mode)).unwrap();

    let failed = restore_stopping(dir.path(), COPY, &|step| {
        if step == Step::Renamed {
            set(0o500);
        }
        false
    })
    .unwrap_err();

    let said = "the database is already the copy pre-rust-000001-go-1";
    assert!(failed.to_string().contains(said), "{failed}");
    assert_eq!(rows(&dir.join(DB_FILE_NAME)), ["from go"]);
    let refused = Store::open(dir.path(), &clock(), &ids).map(drop).unwrap_err();
    assert!(refused.to_string().contains(said), "{refused}");
    set(0o700);
    rust_start(dir.path(), &ids, "SELECT 1").await;
    assert_eq!(fs::read_to_string(workspace.join("accepted.toml")).unwrap(), "before");
}
