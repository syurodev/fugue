use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::{FakeClock, SystemClock};
use fugue_platform::errcode::{expose, Code, Error};
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_storage::{db_error, Store};
use fugue_vault::{SqlKeyringStore, Vault};

use crate::{Scope, SecretStore};

mod services;
mod store;

/// The minimum-cost keyring of the Go host's tests, so that an unlock does not take long.
const KEYRING: &str = include_str!("../../../../../internal/vault/testdata/keyring-cheap.json");
pub(crate) const PASSWORD: &str = "master-pw";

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
        if seed_keyring {
            store
                .call(|conn| {
                    conn.execute("INSERT INTO vault_meta (id, data) VALUES ('keyring', ?)", [KEYRING.as_bytes()])
                        .map_err(|err| db_error("seed the keyring", err))
                })
                .await
                .unwrap();
        }
        let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_millis(1_793_613_600_500)));
        let vault =
            Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &Sequence::new("vault"), Arc::new(OsRandom), clock.clone()).unwrap();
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
