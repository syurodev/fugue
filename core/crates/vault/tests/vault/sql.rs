//! The keyring store over a real database.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, Weak};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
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

/// [`KeyringStore::create`] for a caller that stays.
fn create(keyrings: &SqlKeyringStore, keyring: &[u8]) -> Result<(), Error> {
    let caller = Arc::new(());
    keyrings.create(keyring, &Arc::downgrade(&caller))
}

/// The SQL store with the storage thread held by another call when `create` reaches it.
struct Busy {
    keyrings: SqlKeyringStore,
    store: Arc<Store>,
    at_create: tokio::sync::mpsc::UnboundedSender<()>,
    release: Mutex<Option<mpsc::Receiver<()>>>,
}

impl KeyringStore for Busy {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        self.keyrings.load()
    }

    fn create(&self, keyring: &[u8], caller: &Weak<()>) -> Result<(), Error> {
        let release = self.release.lock().unwrap().take().unwrap();
        let store = Arc::clone(&self.store);
        let (held, holding) = mpsc::channel();
        std::thread::spawn(move || {
            store.call_blocking(DEADLINE, move |_| {
                held.send(()).unwrap();
                let _ = release.recv();
                Ok(())
            })
        });
        holding.recv().unwrap();
        self.at_create.send(()).unwrap();
        self.keyrings.create(keyring, caller)
    }
}

#[tokio::test]
async fn a_setup_abandoned_while_the_storage_thread_is_busy_stores_nothing() {
    let dir = DataDir::new();
    let store = dir.open();
    let (at_create, mut reached) = tokio::sync::mpsc::unbounded_channel();
    let (release, released) = mpsc::channel();
    let busy = Busy {
        keyrings: SqlKeyringStore::new(Arc::clone(&store)),
        store: Arc::clone(&store),
        at_create,
        release: Mutex::new(Some(released)),
    };
    let vault = Vault::new(busy, &Sequence::new("inc"), Arc::new(OsRandom), clock()).unwrap();

    let caller = vault.clone();
    let setup = tokio::spawn(async move { caller.setup(secret(PASSWORD)).await.map(drop) });
    reached.recv().await.unwrap();
    setup.abort();
    assert!(setup.await.unwrap_err().is_cancelled());
    release.send(()).unwrap();
    vault.shutdown(DEADLINE).await.unwrap();

    assert!(SqlKeyringStore::new(store).load().unwrap().is_none(), "the abandoned setup stored a keyring");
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
    create(&keyrings, b"first").unwrap();
    assert_eq!(code(create(&keyrings, b"second")), Code::AlreadyExists);
    assert_eq!(keyrings.load().unwrap().as_deref(), Some(b"first".as_slice()));
}

#[test]
fn a_database_that_cannot_answer_is_never_an_absent_keyring() {
    let dir = DataDir::new();
    let store = dir.open();
    let keyrings = SqlKeyringStore::new(Arc::clone(&store));
    assert_eq!(code(create(&keyrings, &vec![0; 64 * 1024 + 1])), Code::Internal);

    for broken in [
        "INSERT INTO vault_meta (id, data) VALUES ('keyring', zeroblob(65537))",
        "UPDATE vault_meta SET data = 'text'",
        "DROP TABLE vault_meta",
    ] {
        execute(&store, broken);
        assert_eq!(code(keyrings.load()), Code::Internal, "{broken}");
    }
    assert_eq!(code(create(&keyrings, b"first")), Code::Internal);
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
    create(&SqlKeyringStore::new(Arc::clone(&store)), records().keyring.as_bytes()).unwrap();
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
