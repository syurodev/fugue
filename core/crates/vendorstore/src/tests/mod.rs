//! The stores, the fixtures and the hooks the tests share.

mod batching;
mod bench;
mod claim;
mod crash;
mod go_written;
mod guards;
mod isolation;
mod kept;
mod moves;
mod open_payloads;
mod pull_accounts;
mod pulls;
mod reads;
mod safety;
mod writer;

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::{FakeClock, SystemClock};
use fugue_platform::errcode::Error;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_storage::rusqlite::Connection;
use fugue_storage::{db_error, Store};
use fugue_vault::{SqlKeyringStore, Vault};

use crate::{Config, Event, Item, ItemMetadata, Session, VendorStore};

pub(crate) const DEADLINE: Duration = Duration::from_secs(10);
/// The minimum-cost keyring of the Go host's tests, so that an unlock does not take long.
const KEYRING: &str = include_str!("../../../../../internal/vault/testdata/keyring-cheap.json");
const PASSWORD: &str = "master-pw";

type Hook = Box<dyn FnMut() -> Result<(), Error> + Send>;

/// What a test sees of and does to the writer.
#[derive(Default)]
pub(crate) struct Probe {
    commits: AtomicU64,
    hook: Mutex<Option<Hook>>,
    key_hook: Mutex<Option<Box<dyn FnMut() + Send>>>,
}

impl Probe {
    /// Runs on the storage thread right before a commit.
    pub(crate) fn before_commit(&self) -> Result<(), Error> {
        self.hook.lock().unwrap_or_else(PoisonError::into_inner).as_mut().map_or(Ok(()), |hook| hook())
    }

    /// Runs on the storage thread after a payload call took its vault epoch and before it uses a
    /// key.
    pub(crate) fn before_key_use(&self) {
        if let Some(hook) = self.key_hook.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            hook();
        }
    }

    pub(crate) fn set_key_hook(&self, hook: impl FnMut() + Send + 'static) {
        *self.key_hook.lock().unwrap() = Some(Box::new(hook));
    }

    pub(crate) fn committed(&self) {
        self.commits.fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) fn commits(&self) -> u64 {
        self.commits.load(Ordering::SeqCst)
    }

    pub(crate) fn set_hook(&self, hook: impl FnMut() -> Result<(), Error> + Send + 'static) {
        *self.hook.lock().unwrap() = Some(Box::new(hook));
    }

    pub(crate) fn clear_hook(&self) {
        *self.hook.lock().unwrap() = None;
    }
}

static DIRS: AtomicU64 = AtomicU64::new(0);

/// A private directory, removed when dropped.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        let seq = DIRS.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("fugue-vendorstore-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct Fixture {
    pub(crate) vendor: Arc<VendorStore>,
    pub(crate) store: Arc<Store>,
    pub(crate) vault: Vault,
    pub(crate) clock: Arc<FakeClock>,
}

/// A store on `dir` with an unlocked vault.
pub(crate) async fn open(dir: &Path, config: Config) -> Fixture {
    let store = Arc::new(Store::open(dir, &SystemClock, &Sequence::new("host")).unwrap());
    store
        .call(|conn| {
            conn.execute("INSERT OR IGNORE INTO vault_meta (id, data) VALUES ('keyring', ?)", [KEYRING.as_bytes()])
                .map_err(|err| db_error("seed the keyring", err))
        })
        .await
        .unwrap();
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_793_613_600)));
    let keyring = SqlKeyringStore::new(Arc::clone(&store));
    let vault = Vault::new(keyring, &Sequence::new("vault"), Arc::new(OsRandom), clock.clone()).unwrap();
    vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    let vendor = VendorStore::new(Arc::clone(&store), vault.clone(), clock.clone(), Arc::new(OsRandom), config).unwrap();
    Fixture { vendor: Arc::new(vendor), store, vault, clock }
}

pub(crate) async fn fixture(dir: &TempDir) -> Fixture {
    open(dir.path(), Config::default()).await
}

impl Fixture {
    pub(crate) async fn session(&self, id: &str) {
        self.vendor.create_session(session(id)).await.unwrap();
    }

    pub(crate) async fn shutdown(self) {
        self.vendor.close(DEADLINE).await.unwrap();
        self.vault.shutdown(DEADLINE).await.unwrap();
        self.store.close(DEADLINE).await.unwrap();
    }

    /// The one text column of `query`, read behind the store's back.
    pub(crate) async fn column(&self, query: &'static str) -> Vec<String> {
        self.store.call(move |conn| Ok(column(conn, query))).await.unwrap()
    }

    pub(crate) async fn execute(&self, statement: &'static str) -> bool {
        self.store.call(move |conn| Ok(conn.execute_batch(statement).is_ok())).await.unwrap()
    }

    /// Holds the storage thread until the returned guard is dropped.
    pub(crate) async fn hold_storage(&self) -> Held {
        let (entered, inside) = tokio::sync::oneshot::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let store = Arc::clone(&self.store);
        let task = tokio::spawn(async move {
            store
                .call(move |_| {
                    let _ = entered.send(());
                    let _ = released.recv();
                    Ok(())
                })
                .await
        });
        inside.await.unwrap();
        Held { release, task }
    }
}

pub(crate) struct Held {
    release: std::sync::mpsc::Sender<()>,
    task: tokio::task::JoinHandle<Result<(), Error>>,
}

impl Held {
    pub(crate) async fn release(self) {
        drop(self.release);
        self.task.await.unwrap().unwrap();
    }
}

/// Every byte the database of `dir` has on the disk: the file, and what lies beside it.
pub(crate) fn on_disk(dir: &Path) -> Vec<u8> {
    let name = fugue_storage::DB_FILE_NAME;
    ["", "-wal", "-journal"].iter().filter_map(|side| fs::read(dir.join(format!("{name}{side}"))).ok()).flatten().collect()
}

pub(crate) fn column(conn: &Connection, query: &str) -> Vec<String> {
    let mut statement = conn.prepare(query).unwrap();
    let rows = statement.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

pub(crate) fn session(id: &str) -> Session {
    Session {
        id: id.to_owned(),
        vendor: "claude".to_owned(),
        account_id: "account".to_owned(),
        role: "lead".to_owned(),
        state: "starting".to_owned(),
        ..Session::default()
    }
}

/// A metadata-only event.
pub(crate) fn plain() -> Event {
    Event::new("UsageObserved")
}

/// An event with a sealed payload.
pub(crate) fn sealed(body: &[u8]) -> Event {
    Event { payload: Some(Secret::new(body.to_vec())), ..plain() }
}

pub(crate) fn turn(id: &str) -> Event {
    Event { turn_id: id.to_owned(), ..Event::new("VendorTurnStarted") }
}

pub(crate) fn item(id: &str, kind: &str, metadata: ItemMetadata) -> Event {
    let item = Item { id: id.to_owned(), turn_id: "t".to_owned(), kind: kind.to_owned(), metadata, ..Item::default() };
    Event { item: Some(item), ..Event::new("TranscriptItemRecorded") }
}
