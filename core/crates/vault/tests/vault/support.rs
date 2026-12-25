//! The stores, the vectors and the small fixtures.

use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::{Clock, FakeClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, Random, Sequence};
use fugue_platform::redact::Secret;
use fugue_vault::{KeyringStore, RecordBinding, State, Vault};
use serde::Deserialize;
use tokio::sync::mpsc;

pub(crate) const PASSWORD: &[u8] = b"master-pw";
pub(crate) const RECOVERY_KEY: &[u8] = b"recovery-secret";
pub(crate) const BINDING: RecordBinding<'static> = RecordBinding { record_type: "exec.session_key", record_id: "sess-1", key_id: "v1" };

#[derive(Deserialize)]
pub(crate) struct Records {
    pub(crate) keyring: String,
    pub(crate) golden: String,
    pub(crate) records: Vec<RecordVector>,
    pub(crate) refusals: Vec<RefusalVector>,
}

#[derive(Deserialize)]
pub(crate) struct RecordVector {
    pub(crate) record_type: String,
    pub(crate) record_id: String,
    pub(crate) key_id: String,
    pub(crate) nonce: String,
    pub(crate) plaintext: String,
    pub(crate) sealed: String,
}

#[derive(Deserialize)]
pub(crate) struct RefusalVector {
    pub(crate) name: String,
    pub(crate) input: String,
    pub(crate) result: String,
}

pub(crate) fn records() -> Records {
    serde_json::from_str(include_str!("../../testdata/records.json")).unwrap()
}

pub(crate) fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

/// Holds a store call until the test lets it go.
pub(crate) struct Gate {
    entered: mpsc::UnboundedSender<()>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
}

pub(crate) struct Held {
    pub(crate) entered: mpsc::UnboundedReceiver<()>,
    /// Never sent on: dropping it releases the call.
    _release: std::sync::mpsc::Sender<()>,
}

/// A gate and its test side. Dropping the test side opens the gate for good.
pub(crate) fn gate() -> (Gate, Held) {
    let (entered, entries) = mpsc::unbounded_channel();
    let (release, releases) = std::sync::mpsc::channel();
    (Gate { entered, release: Mutex::new(releases) }, Held { entered: entries, _release: release })
}

impl Gate {
    fn pass(&self) {
        // Either send fails only when the test no longer watches.
        let _ = self.entered.send(());
        let _ = self.release.lock().unwrap().recv();
    }
}

#[derive(Default)]
pub(crate) struct Faults {
    pub(crate) load: Option<Code>,
    pub(crate) create: Option<Code>,
}

/// An in-memory store that survives the vaults over it, with faults and gates.
#[derive(Clone, Default)]
pub(crate) struct Store {
    pub(crate) keyring: Arc<Mutex<Option<Vec<u8>>>>,
    pub(crate) faults: Arc<Mutex<Faults>>,
    pub(crate) on_load: Arc<Mutex<Option<Gate>>>,
    pub(crate) on_create: Arc<Mutex<Option<Gate>>>,
}

impl Store {
    pub(crate) fn cheap() -> Self {
        Self::holding(records().keyring.into_bytes())
    }

    pub(crate) fn holding(keyring: Vec<u8>) -> Self {
        Self { keyring: Arc::new(Mutex::new(Some(keyring))), ..Self::default() }
    }

    pub(crate) fn saved(&self) -> Option<Vec<u8>> {
        self.keyring.lock().unwrap().clone()
    }

    pub(crate) fn gate_load(&self) -> Held {
        let (gate, held) = gate();
        *self.on_load.lock().unwrap() = Some(gate);
        held
    }

    pub(crate) fn gate_create(&self) -> Held {
        let (gate, held) = gate();
        *self.on_create.lock().unwrap() = Some(gate);
        held
    }
}

impl KeyringStore for Store {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        if let Some(gate) = self.on_load.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            gate.pass();
        }
        match self.faults.lock().unwrap().load {
            Some(code) => Err(Error::new(code, "store is down")),
            None => Ok(self.saved()),
        }
    }

    fn create(&self, keyring: &[u8], _caller: &Weak<()>) -> Result<(), Error> {
        if let Some(gate) = self.on_create.lock().unwrap().as_ref() {
            gate.pass();
        }
        if let Some(code) = self.faults.lock().unwrap().create {
            return Err(Error::new(code, "store is down"));
        }
        let mut saved = self.keyring.lock().unwrap();
        if saved.is_some() {
            return Err(Error::new(Code::AlreadyExists, "keyring exists"));
        }
        *saved = Some(keyring.to_vec());
        Ok(())
    }
}

pub(crate) fn clock() -> Arc<FakeClock> {
    Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000)))
}

/// A clock that can also be set back.
pub(crate) struct SetClock(Mutex<SystemTime>);

impl SetClock {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000))))
    }

    pub(crate) fn forward(&self, seconds: u64) {
        *self.0.lock().unwrap() += Duration::from_secs(seconds);
    }

    pub(crate) fn back(&self, seconds: u64) {
        *self.0.lock().unwrap() -= Duration::from_secs(seconds);
    }
}

impl Clock for SetClock {
    fn now(&self) -> SystemTime {
        *self.0.lock().unwrap()
    }
}

pub(crate) fn vault_with(store: Store, random: Arc<dyn Random>, clock: Arc<dyn Clock>) -> Vault {
    Vault::new(store, &Sequence::new("inc"), random, clock).unwrap()
}

pub(crate) fn vault_over(store: Store) -> Vault {
    vault_with(store, Arc::new(OsRandom), clock())
}

pub(crate) fn secret(bytes: &[u8]) -> Secret<Vec<u8>> {
    Secret::new(bytes.to_vec())
}

pub(crate) async fn unlocked() -> Vault {
    let vault = vault_over(Store::cheap());
    vault.unlock(secret(PASSWORD)).await.unwrap();
    vault
}

pub(crate) fn state(vault: &Vault) -> (State, u64) {
    let snapshot = vault.snapshot();
    (snapshot.state, snapshot.revision)
}

pub(crate) fn code<T>(result: Result<T, Error>) -> Code {
    match result {
        Ok(_) => panic!("accepted"),
        Err(err) => err.code(),
    }
}
