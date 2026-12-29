//! A database as the Go host left it (`testdata/go_written`): it opens as it is, the start is
//! counted and what was in it stays.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

use super::*;
use crate::{db_error, Store, DB_FILE_NAME};

const DATABASE: &[u8] = include_bytes!("../../testdata/go_written/database.fixture");

#[tokio::test]
async fn a_database_the_go_host_wrote_opens_as_it_is() {
    let dir = TempDir::new();
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.path().join(DB_FILE_NAME)).unwrap();
    file.write_all(DATABASE).unwrap();
    drop(file);
    let store = Store::open(dir.path(), &clock(), &ids()).unwrap();
    // The fixture was last started as the third, so this start is the fourth.
    assert_eq!(store.incarnation().lock_generation, 4);
    let counted = store
        .call(|conn| {
            let count = |table: &str| {
                let sql = format!("SELECT COUNT(*) FROM {table}");
                conn.query_row(&sql, [], |row| row.get::<_, i64>(0)).map_err(|err| db_error("count rows", err))
            };
            ["workspaces", "app_windows", "vendor_sessions", "workspace_memory_entries"]
                .map(count)
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
        })
        .await
        .unwrap();
    assert_eq!(counted, [1, 1, 1, 1]);
    store.close(std::time::Duration::from_secs(10)).await.unwrap();
}
