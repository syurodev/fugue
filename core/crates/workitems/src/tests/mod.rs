//! The fixture: a store in a private directory, the cheap keyring of the Go host's tests, a fake
//! clock and ids counted like the Go vectors count them.

use std::fs;
use std::future::{poll_fn, Future};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::task::Poll;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::{Clock, FakeClock, SystemClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{Random, RandomError, Sequence};
use fugue_platform::redact::Secret;
use fugue_storage::{db_error, Store};
use fugue_vault::{KeyringStore, Vault};

use crate::{Change, CreateLocalInput, EventSink, Parts, RootCheck, RootChecker, WorkItem, WorkItems};

mod branch;
mod parity;
mod rows;
mod rules;
mod store;
mod text;
mod views;

/// The minimum-cost keyring of the Go host's tests, so that an unlock does not take long.
const KEYRING: &str = include_str!("../../../../../internal/vault/testdata/keyring-cheap.json");
const PASSWORD: &str = "master-pw";
/// 2026-11-29T10:00:00Z, where the Go vectors start.
pub(crate) const START_MS: u64 = 1_795_946_400_000;

/// A keyring in memory; it takes one that a setup makes.
struct MemoryKeyring(Mutex<Option<Vec<u8>>>);

impl KeyringStore for MemoryKeyring {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn create(&self, keyring: &[u8], _: &Weak<()>) -> Result<(), Error> {
        *self.0.lock().unwrap() = Some(keyring.to_vec());
        Ok(())
    }
}

/// The bytes 0, 1, 2, … so that the sealed bytes of two runs are the same.
#[derive(Default)]
struct Counting(AtomicU8);

impl Random for Counting {
    fn fill(&self, buf: &mut [u8]) -> Result<(), RandomError> {
        for byte in buf {
            *byte = self.0.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

/// A fake clock that can lock the vault the next time the time is read: after a write has
/// sealed its content and before it commits.
pub(crate) struct TestClock {
    pub(crate) fake: FakeClock,
    lock_on_read: AtomicBool,
    vault: Mutex<Option<Vault>>,
}

impl TestClock {
    pub(crate) fn lock_vault_on_next_read(&self) {
        self.lock_on_read.store(true, Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now(&self) -> SystemTime {
        if self.lock_on_read.swap(false, Ordering::SeqCst) {
            if let Some(vault) = self.vault.lock().unwrap().as_ref() {
                vault.lock();
            }
        }
        self.fake.now()
    }
}

/// `ws-1` has the roots whose name starts with `repo-`. A gate holds the next answer back.
#[derive(Default)]
pub(crate) struct Roots {
    pub(crate) gate: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    pub(crate) fail: AtomicBool,
}

impl RootChecker for Roots {
    fn has_root<'a>(&'a self, workspace_id: &'a str, root_name: &'a str) -> RootCheck<'a> {
        let gate = self.gate.lock().unwrap().take();
        Box::pin(async move {
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            match self.fail.load(Ordering::SeqCst) {
                true => Err(Error::new(Code::NotFound, "no such workspace")),
                false => Ok(workspace_id == "ws-1" && root_name.starts_with("repo-")),
            }
        })
    }
}

#[derive(Default)]
pub(crate) struct Recorder(pub(crate) Mutex<Vec<Change>>);

impl EventSink for Recorder {
    fn changed(&self, change: &Change) {
        self.0.lock().unwrap().push(change.clone());
    }
}

static DIRS: AtomicU64 = AtomicU64::new(0);

/// A new private directory.
pub(crate) fn scratch() -> PathBuf {
    let n = DIRS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("fugue-workitems-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    dir
}

pub(crate) struct Fixture {
    dir: PathBuf,
    pub(crate) store: Arc<Store>,
    pub(crate) vault: Vault,
    pub(crate) clock: Arc<TestClock>,
    pub(crate) roots: Arc<Roots>,
    pub(crate) events: Arc<Recorder>,
    pub(crate) items: WorkItems,
}

impl Fixture {
    fn over(keyring: Option<&str>) -> Self {
        let dir = scratch();
        let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
        let clock = Arc::new(TestClock {
            fake: FakeClock::new(UNIX_EPOCH + Duration::from_millis(START_MS)),
            lock_on_read: AtomicBool::new(false),
            vault: Mutex::new(None),
        });
        let keyring = MemoryKeyring(Mutex::new(keyring.map(|keyring| keyring.as_bytes().to_vec())));
        let vault = Vault::new(keyring, &Sequence::new("vault"), Arc::new(Counting::default()), clock.clone()).unwrap();
        *clock.vault.lock().unwrap() = Some(vault.clone());
        let (roots, events) = (Arc::new(Roots::default()), Arc::new(Recorder::default()));
        let items = WorkItems::new(Parts {
            store: Arc::clone(&store),
            vault: vault.clone(),
            clock: clock.clone(),
            ids: Arc::new(Sequence::new("id")),
            roots: roots.clone(),
            events: events.clone(),
            before_held: Default::default(),
        });
        Self { dir, store, vault, clock, roots, events, items }
    }

    pub(crate) async fn unlocked() -> Self {
        let fixture = Self::over(Some(KEYRING));
        fixture.unlock().await;
        fixture
    }

    /// No keyring yet.
    pub(crate) fn unconfigured() -> Self {
        Self::over(None)
    }

    pub(crate) async fn unlock(&self) {
        self.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    }

    /// Makes a keyring of its own, with a key nothing else was sealed under.
    pub(crate) async fn set_up_another_key(&self) {
        self.vault.setup(Secret::new(b"another password".to_vec())).await.unwrap();
    }

    /// Locks the vault once the next call has read its content, before it answers or commits.
    pub(crate) fn lock_vault_before_the_next_answer(&self) {
        let vault = self.vault.clone();
        *self.items.parts.before_held.lock().unwrap() = Some(Box::new(move || vault.lock()));
    }

    pub(crate) async fn local(&self, title: &str) -> WorkItem {
        let input = CreateLocalInput { workspace_id: "ws-1".into(), title: title.into(), ..Default::default() };
        self.items.create_local_item(input).await.unwrap()
    }

    pub(crate) async fn sql(&self, statements: &'static str) {
        let work = move |conn: &mut fugue_storage::rusqlite::Connection| {
            conn.execute_batch(statements).map_err(|err| db_error("test statements", err))
        };
        self.store.call(work).await.unwrap();
    }

    /// Keeps the storage thread busy until the sender is used or dropped: what is asked for
    /// meanwhile queues behind.
    pub(crate) async fn hold_storage(&self) -> Sender<()> {
        let (started, starts) = tokio::sync::oneshot::channel();
        let (release, held) = channel::<()>();
        let store = Arc::clone(&self.store);
        tokio::spawn(async move {
            store
                .call(move |_| {
                    let _ = started.send(());
                    let _ = held.recv();
                    Ok(())
                })
                .await
        });
        starts.await.unwrap();
        release
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Polls once, which starts whatever the future starts before it first waits.
pub(crate) async fn start<F: Future>(mut work: Pin<&mut F>) -> bool {
    poll_fn(|cx| Poll::Ready(work.as_mut().poll(cx).is_ready())).await
}
