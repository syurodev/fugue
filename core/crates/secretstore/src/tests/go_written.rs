//! The secrets as the Go host stored them (`storage/testdata/go_written`, made once by a run of
//! the Go host; every value in it is made up).

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::{io::Write, sync::Arc};

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_storage::Store;
use fugue_vault::{SqlKeyringStore, Vault};

use super::{value, PASSWORD};
use crate::{Scope, SecretStore};

const DATABASE: &[u8] = include_bytes!("../../../storage/testdata/go_written/database.fixture");

#[tokio::test]
async fn what_the_go_host_stored_is_listed_opened_and_replaced() {
    let dir = std::env::temp_dir().join(format!("fugue-secretstore-go-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join("fugue.db")).unwrap();
    file.write_all(DATABASE).unwrap();
    drop(file);
    let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
    let vault =
        Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &Sequence::new("vault"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap();
    vault.unlock(value(PASSWORD)).await.unwrap();
    let secrets = SecretStore::new(Arc::clone(&store), vault, Arc::new(SystemClock), Arc::new(Sequence::new("rust")));

    let listed = secrets.list(None).await.unwrap();
    let named: Vec<_> = listed.iter().map(|m| (m.name.as_str(), m.scope.kind.as_str(), m.scope.id.as_str())).collect();
    assert_eq!(named, [("go-global", "global", ""), ("go-workspace", "workspace", "contract-ws-1")]);
    assert!(listed.iter().all(|m| m.description == "made on go <&>"));

    // Every record opens: the user's, and those the SSH and database modules own.
    let known = secrets.known_values().await.unwrap();
    assert!(known.failed.is_none());
    let values: BTreeSet<&[u8]> = known.values.iter().map(|known| known.value.reveal().as_slice()).collect();
    let stored: [&[u8]; 8] = [
        b"go-global-value-2",
        b"go-workspace-value",
        b"go-db-password-2",
        b"go-db-password-3",
        b"go-db-password-4",
        b"go-db-key-password",
        b"remote-login-7c1a",
        b"go-key-passphrase",
    ];
    assert_eq!(values, BTreeSet::from(stored));

    let journal = secrets.changes_since(0).await.unwrap();
    let of_user: Vec<_> = journal.iter().filter(|c| c.name.starts_with("go-")).map(|c| (c.kind.as_str(), c.name.as_str())).collect();
    let put = "secret_put";
    assert_eq!(of_user, [(put, "go-global"), (put, "go-global"), (put, "go-workspace"), (put, "go-gone"), ("secret_deleted", "go-gone")]);

    // A second put of a name the Go host stored replaces that record.
    let (replaced, sequence) = secrets.put(Scope::global(), "go-global", "", value("rust-value-9")).await.unwrap();
    assert_eq!(replaced.secret_id, listed[0].secret_id);
    assert_eq!(sequence, journal.last().unwrap().sequence + 1);
    assert_eq!(secrets.list(None).await.unwrap().len(), 2);
    store.close(std::time::Duration::from_secs(10)).await.unwrap();
    fs::remove_dir_all(&dir).unwrap();
}
