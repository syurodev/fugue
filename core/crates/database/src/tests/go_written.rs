//! The database connections as the Go host stored them (`storage/testdata/go_written`): the rows,
//! their passwords and the name the Go host gives a password's record.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::sync::Arc;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_secretstore::SecretStore;
use fugue_storage::{db_error, Store};
use fugue_vault::{SqlKeyringStore, Vault};

use super::{draft_of, secret, Recorder};
use crate::memory::Slot;
use crate::{Database, Listed, Listing, Parts, SaveInput, Secrets};

const DATABASE: &[u8] = include_bytes!("../../../storage/testdata/go_written/database.fixture");
const WORKSPACE: &str = "contract-ws-1";

async fn records(store: &Store, connection: &str) -> Vec<String> {
    let like = format!("database.{connection}.%");
    store
        .call(move |conn| {
            let fail = |e| db_error("read the records", e);
            let mut statement = conn.prepare("SELECT name FROM secret_records WHERE name LIKE ?1 ORDER BY name").map_err(fail)?;
            let rows = statement.query_map([like], |row| row.get(0)).map_err(fail)?;
            rows.collect::<Result<Vec<String>, _>>().map_err(fail)
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn what_the_go_host_saved_is_read_and_its_password_record_taken_over() {
    let dir = std::env::temp_dir().join(format!("fugue-database-go-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join("fugue.db")).unwrap();
    file.write_all(DATABASE).unwrap();
    drop(file);
    let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
    let vault =
        Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &Sequence::new("vault"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap();
    vault.unlock(secret("master-pw")).await.unwrap();
    let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), Arc::new(SystemClock), Arc::new(Sequence::new("rust")));
    let db = Database::new(Parts {
        store: Arc::clone(&store),
        vault,
        secrets,
        clock: Arc::new(SystemClock),
        ids: Arc::new(Sequence::new("rust-conn")),
        ssh: None,
        host: Arc::new(Recorder::default()),
    });

    let Listing::Full(listed) = db.list(WORKSPACE).await.unwrap() else { panic!("the vault is unlocked") };
    let open: Vec<_> = listed
        .into_iter()
        .map(|listed| match listed {
            Listed::Open(c) => *c,
            Listed::Damaged(row) => panic!("a row of the Go host does not open: {}", row.name),
        })
        .collect();
    let stored: Vec<_> = open.iter().map(|c| (c.settings.name.as_str(), c.has_password)).collect();
    assert_eq!(stored, [("go-never", false), ("go-password", true), ("go-scoped", true)]);
    for (connection, password) in [(&open[1], "go-db-password-2"), (&open[2], "go-db-password-3")] {
        let read = db.secret(connection, Slot::Password).await.unwrap().unwrap();
        assert_eq!(read.as_slice(), password.as_bytes(), "{}", connection.settings.name);
    }

    let [first, second] = Slot::Password.secret_names(&open[1].id);
    assert_eq!(records(&store, &open[1].id).await, [first]);
    let secrets = Secrets { password: secret("rust-db-password"), ..Secrets::default() };
    let saved = db.save(SaveInput { draft: draft_of(&open[1]), secrets, ..SaveInput::default() }).await.unwrap();
    assert_eq!(records(&store, &saved.id).await, [second]);
    let read = db.secret(&saved, Slot::Password).await.unwrap().unwrap();
    assert_eq!(read.as_slice(), b"rust-db-password");

    db.close().await;
    store.close(std::time::Duration::from_secs(10)).await.unwrap();
    fs::remove_dir_all(&dir).unwrap();
}
