//! The keyring store over a real database.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_storage::{DirLock, Store};
use fugue_vault::{KeyringStore, SqlKeyringStore, State, Vault};

use crate::support::{clock, code, records, secret, PASSWORD};

const DEADLINE: Duration = Duration::from_secs(30);

/// A data directory the store creates and the test removes.
struct DataDir(PathBuf);

impl DataDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!("fugue-vault-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        Self(std::env::temp_dir().join(name))
    }

    fn open(&self) -> Arc<Store> {
        Arc::new(Store::open(&self.0, clock().as_ref(), &Sequence::new("host")).unwrap())
    }
}

impl Drop for DataDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn execute(store: &Store, sql: &'static str) {
    let run = store.call_blocking(DEADLINE, move |conn| {
        conn.execute_batch(sql).unwrap();
        Ok(())
    });
    run.unwrap();
}

#[test]
fn it_holds_one_keyring_and_never_replaces_it() {
    let dir = DataDir::new();
    let keyrings = SqlKeyringStore::new(dir.open());
    assert_eq!(keyrings.load().unwrap(), None);
    keyrings.create(b"first").unwrap();
    assert_eq!(code(keyrings.create(b"second")), Code::AlreadyExists);
    assert_eq!(keyrings.load().unwrap().as_deref(), Some(b"first".as_slice()));
}

#[test]
fn a_database_that_cannot_answer_is_never_an_absent_keyring() {
    let dir = DataDir::new();
    let store = dir.open();
    let keyrings = SqlKeyringStore::new(Arc::clone(&store));
    assert_eq!(code(keyrings.create(&vec![0; 64 * 1024 + 1])), Code::Internal);

    for broken in [
        "INSERT INTO vault_meta (id, data) VALUES ('keyring', zeroblob(65537))",
        "UPDATE vault_meta SET data = 'text'",
        "DROP TABLE vault_meta",
    ] {
        execute(&store, broken);
        assert_eq!(code(keyrings.load()), Code::Internal, "{broken}");
    }
    assert_eq!(code(keyrings.create(b"first")), Code::Internal);
}

#[tokio::test]
async fn a_vault_over_it_unlocks_again_after_a_restart() {
    let dir = DataDir::new();
    let open = |store: &Arc<Store>| {
        let keyrings = SqlKeyringStore::new(Arc::clone(store));
        // On a runtime thread: the store must not need the runtime.
        Vault::new(keyrings, &Sequence::new("inc"), Arc::new(OsRandom), clock()).unwrap()
    };

    let store = dir.open();
    assert_eq!(open(&store).snapshot().state, State::NotConfigured);
    SqlKeyringStore::new(Arc::clone(&store)).create(records().keyring.as_bytes()).unwrap();
    let vault = open(&store);
    vault.unlock(secret(PASSWORD)).await.unwrap();
    // The order of a shutdown: the vault, then the store.
    vault.shutdown(DEADLINE).await.unwrap();
    store.close(DEADLINE).await.unwrap();
    DirLock::acquire(&dir.0).unwrap();

    // A closed store leaves a new vault locked, not unconfigured.
    assert_eq!(open(&store).snapshot().state, State::Locked);

    let vault = open(&dir.open());
    assert_eq!(vault.snapshot().state, State::Locked);
    vault.unlock(secret(PASSWORD)).await.unwrap();
    assert_eq!(vault.snapshot().state, State::Unlocked);
}
