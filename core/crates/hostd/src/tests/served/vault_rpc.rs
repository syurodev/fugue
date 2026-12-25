//! Setup and unlock by recovery key.

use std::sync::{mpsc, Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::Error;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_proto::generated::fugue::vault::v1 as pb;
use fugue_rpc::CallError;
use fugue_vault::{KeyringStore, Vault};

use super::{Client, Host, Setup, DEADLINE, PASSWORD};

const PASSPHRASE: &str = "canary-passphrase-41d2";

async fn setup(client: &Client, passphrase: &str) -> Result<pb::SetupResponse, CallError> {
    client.setup(pb::SetupRequest { passphrase: passphrase.as_bytes().to_vec(), ..Default::default() }).await
}

async fn unlock(client: &Client, passphrase: &str) -> Result<pb::UnlockResponse, CallError> {
    client.unlock(pb::UnlockRequest { passphrase: passphrase.as_bytes().to_vec(), ..Default::default() }).await
}

async fn recover(client: &Client, key: &[u8]) -> Result<pb::UnlockWithRecoveryResponse, CallError> {
    client.recover(pb::UnlockWithRecoveryRequest { recovery_key: key.to_vec(), ..Default::default() }).await
}

async fn state(client: &Client) -> String {
    let status = client.vault_status(pb::GetStatusRequest::default()).await.unwrap();
    status.status.state.clone()
}

fn refusal<T>(result: Result<T, CallError>) -> (&'static str, String) {
    let Err(error) = result else { panic!("the call was accepted") };
    (error.code, error.host_message.unwrap_or_default())
}

/// The recovery key is in the one answer of the setup and nowhere else, and it opens the vault.
#[tokio::test]
async fn a_setup_gives_its_recovery_key_once_and_keeps_its_secrets() {
    let host = Host::start(Setup::default()).await;
    let app = host.app().await;
    let mut events = host.core.hub.subscribe("vault", None).await.unwrap();
    let (snapshot, _) = events.take_snapshot().unwrap();
    let mut seen = String::from_utf8(snapshot).unwrap();

    seen.push_str(&format!("{:?}", refusal(setup(&app, "canary").await)));
    let stranger = host.connect().await;
    assert_eq!(refusal(setup(&stranger, PASSPHRASE).await).0, "permission_denied");
    assert_eq!(refusal(recover(&stranger, b"key").await).0, "permission_denied");

    let answer = setup(&app, PASSPHRASE).await.unwrap();
    let key = String::from_utf8(answer.recovery_key.clone()).unwrap();
    assert!(key.len() > 20, "no recovery key");
    assert_eq!(answer.status.state, "unlocked");
    seen.push_str(&format!("{:?}", refusal(setup(&app, PASSPHRASE).await)));
    host.core.vault.lock();
    assert_eq!(recover(&app, key.as_bytes()).await.unwrap().status.state, "unlocked");
    while let Some(Some(event)) = futures::FutureExt::now_or_never(events.next()) {
        seen.push_str(std::str::from_utf8(&event.payload).unwrap());
    }
    seen.push_str(&host.log());
    assert!(!seen.contains(&key) && !seen.contains(PASSPHRASE), "{seen}");
    assert!(!seen.contains("canary"), "{seen}");
    host.stop().await;
}

/// One attempt limit for both ways in: what the recovery key used up, the passphrase does not get
/// back.
#[tokio::test]
async fn wrong_recovery_keys_slow_down_every_way_of_unlocking() {
    let host = Host::start(Setup::default()).await;
    let app = host.app().await;
    let key = setup(&app, PASSPHRASE).await.unwrap().recovery_key;
    host.core.vault.lock();

    let invalid = "the vault passphrase or recovery key is invalid";
    let mut attempts = 0;
    let limited = loop {
        let (code, message) = refusal(recover(&app, b"canary-wrong-recovery-key").await);
        assert!(!message.contains("canary"), "{message}");
        if message != invalid {
            break code;
        }
        attempts += 1;
        assert!(attempts < 20, "wrong keys are never slowed down");
    };
    assert_eq!(limited, "resource_exhausted");
    assert_eq!(refusal(recover(&app, &key).await).0, limited);
    assert_eq!(refusal(unlock(&app, PASSPHRASE).await).0, limited);
    assert_eq!(state(&app).await, "locked");
    host.stop().await;
}

/// A keyring whose `create` holds until the caller of the setup is gone, and then refuses as the
/// SQL keyring does.
struct Held {
    entered: Mutex<mpsc::Sender<()>>,
    gone: mpsc::Sender<bool>,
    stored: Arc<Mutex<bool>>,
}

impl KeyringStore for Held {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        Ok(None)
    }

    fn create(&self, _keyring: &[u8], caller: &Weak<()>) -> Result<(), Error> {
        let _ = self.entered.lock().unwrap().send(());
        let until = Instant::now() + Duration::from_secs(10);
        while caller.strong_count() > 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        let gone = caller.strong_count() == 0;
        let _ = self.gone.send(gone);
        if gone {
            return Err(Error::new(fugue_platform::errcode::Code::Canceled, "the caller is gone"));
        }
        *self.stored.lock().unwrap() = true;
        Ok(())
    }
}

/// A real disconnect: the connection is dropped while the setup runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_setup_whose_caller_disconnects_stores_nothing() {
    let (entered, running) = mpsc::channel();
    let (gone, was_gone) = mpsc::channel();
    let stored = Arc::new(Mutex::new(false));
    let keyring = Held { entered: Mutex::new(entered), gone, stored: Arc::clone(&stored) };
    let held = Vault::new(keyring, &Sequence::new("vault"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap();
    let host = Host::start(Setup { vault: Some(held), ..Default::default() }).await;

    let leaving = host.app().await;
    let call = tokio::spawn(async move { setup(&leaving, PASSPHRASE).await });
    tokio::task::spawn_blocking(move || running.recv_timeout(DEADLINE)).await.unwrap().unwrap();
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());

    let gone = tokio::task::spawn_blocking(move || was_gone.recv_timeout(DEADLINE)).await.unwrap().unwrap();
    assert!(gone, "the setup went on without its caller");
    assert!(!*stored.lock().unwrap());
    let app = host.app().await;
    assert_eq!(state(&app).await, "not_configured");
    assert_ne!(refusal(unlock(&app, PASSWORD).await).0, "");
    host.stop().await;
}
