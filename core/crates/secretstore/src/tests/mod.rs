use std::fs;
use std::future::{poll_fn, Future};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Weak};
use std::task::Poll;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::{FakeClock, SystemClock};
use fugue_platform::errcode::{expose, Code, Error};
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_storage::{db_error, Store};
use fugue_vault::{KeyringStore, Vault};

use crate::{Scope, SecretStore};

mod go_written;
mod redactor;
mod services;
mod store;

/// The minimum-cost keyring of the Go host's tests, so that an unlock does not take long.
const KEYRING: &str = include_str!("../../../../../internal/vault/testdata/keyring-cheap.json");
pub(crate) const PASSWORD: &str = "master-pw";

/// A keyring outside the storage thread, so that an unlock does not queue behind a held one.
struct MemoryKeyring(Option<&'static str>);

impl KeyringStore for MemoryKeyring {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.0.map(|keyring| keyring.as_bytes().to_vec()))
    }

    fn create(&self, _: &[u8], _: &Weak<()>) -> Result<(), Error> {
        Err(Error::new(Code::Internal, "the test keyring is read only"))
    }
}

/// Polls once, which starts whatever the future starts before it first waits.
pub(crate) async fn start<F: Future>(mut work: Pin<&mut F>) -> bool {
    poll_fn(|cx| Poll::Ready(work.as_mut().poll(cx).is_ready())).await
}

static DIRS: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Fixture {
    dir: PathBuf,
    pub(crate) store: Arc<Store>,
    pub(crate) vault: Vault,
    pub(crate) clock: Arc<FakeClock>,
    pub(crate) secrets: SecretStore,
}

impl Fixture {
    /// A store in a private directory with a locked vault over the cheap keyring.
    pub(crate) async fn locked(seed_keyring: bool) -> Self {
        let n = DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fugue-secretstore-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
        let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_millis(1_793_613_600_500)));
        let keyring = MemoryKeyring(seed_keyring.then_some(KEYRING));
        let vault = Vault::new(keyring, &Sequence::new("vault"), Arc::new(OsRandom), clock.clone()).unwrap();
        let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), clock.clone(), Arc::new(Sequence::new("sec")));
        Self { dir, store, vault, clock, secrets }
    }

    pub(crate) async fn unlocked() -> Self {
        let fixture = Self::locked(true).await;
        fixture.unlock().await;
        fixture
    }

    pub(crate) async fn unlock(&self) {
        self.vault.unlock(value(PASSWORD)).await.unwrap();
    }

    pub(crate) async fn put(&self, name: &str, secret: &str) -> String {
        self.secrets.put(Scope::global(), name, "", value(secret)).await.unwrap().0.secret_id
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

    pub(crate) async fn run(&self, statement: &'static str) {
        self.store.call(move |conn| conn.execute_batch(statement).map_err(|e| db_error("test statement", e))).await.unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub(crate) fn value(text: &str) -> Secret<Vec<u8>> {
    Secret::new(text.as_bytes().to_vec())
}

pub(crate) fn refused<T>(result: Result<T, Error>) -> (Code, String) {
    match result {
        Ok(_) => panic!("the call was accepted"),
        // The code and message a client is sent.
        Err(err) => expose(&err),
    }
}
