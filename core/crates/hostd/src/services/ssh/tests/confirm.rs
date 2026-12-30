//! Race test for `Save`: a database connection saved between `prepare` and `commit` must still
//! trigger confirmation and leave no new secret record behind.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::Error;
use fugue_platform::ids::Sequence;
use fugue_platform::redact::Secret;
use fugue_storage::{db_error, Store};
use fugue_transcript::Redactor;
use fugue_vault::{SqlKeyringStore, Vault};
use futures::future::BoxFuture;

use super::super::model::Draft;
use super::super::save::Saved;
use super::{draft, edit, PASSWORD};
use crate::config::LogLevel;
use crate::events::EventHub;
use crate::log::HostLogger;
use crate::services::ssh::{self, Ports};
use crate::services::transcript::Masker;

const RACE_SECRET: &str = "canary-race-ssh-secret";

struct InsertOnReread {
    store: Arc<Store>,
    config_id: String,
    fired: AtomicBool,
}

impl Redactor for InsertOnReread {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

impl Masker for InsertOnReread {
    fn generation(&self) -> u64 {
        0
    }

    fn reread(&self) -> BoxFuture<'_, Result<(), Error>> {
        let first = !self.fired.swap(true, Ordering::SeqCst);
        let store = Arc::clone(&self.store);
        let config_id = self.config_id.clone();
        Box::pin(async move {
            if first {
                store
                    .call(move |conn| {
                        conn.execute(
                            "INSERT INTO database_connections \
                             (connection_id, scope_kind, scope_id, name, ssh_config_id, key_id, sealed_body, created_at, updated_at) \
                             VALUES ('db-race', 'global', '', 'race-db', ?1, 'v1', x'00', 1, 1)",
                            [config_id],
                        )
                        .map_err(|e| db_error("insert racing db connection", e))?;
                        Ok(())
                    })
                    .await?;
            }
            Ok(())
        })
    }

    fn mask_once(&self, _value: Secret<Vec<u8>>) {}
    fn keep_masked(&self, _source: Box<dyn Fn(usize) -> Vec<Secret<Vec<u8>>> + Send + Sync>) {}
}

#[tokio::test]
async fn a_database_connection_saved_during_save_still_requires_confirmation() {
    let fx = super::Fixture::new().await;
    let initial = fx.save_with(draft("race-ssh"), RACE_SECRET).await.unwrap();
    let dir = fx.dir.clone();
    let store = Arc::clone(&fx.store);
    let vault = Vault::new(
        SqlKeyringStore::new(Arc::clone(&store)),
        &Sequence::new("vault-race"),
        Arc::new(fugue_platform::ids::OsRandom),
        fx.ssh.clock.clone(),
    )
    .unwrap();
    vault.unlock(Secret::new(PASSWORD.into())).await.unwrap();
    let mask = Arc::new(InsertOnReread { store: Arc::clone(&store), config_id: initial.id.clone(), fired: AtomicBool::new(false) });
    let ssh = ssh::open(Ports {
        store: Arc::clone(&store),
        vault,
        hub: EventHub::new("race".to_owned()),
        logger: Arc::new(HostLogger::open(&dir.join("data"), 0, LogLevel::Debug).unwrap()),
        mask,
        clock: fx.ssh.clock.clone(),
        ids: Arc::new(Sequence::new("ssh-race")),
        home: dir.join("home"),
        user: "me".to_owned(),
        agent_socket: Default::default(),
    })
    .unwrap();

    let records_before = fx.records().await;
    let moved = Draft { host: "redirected.test".to_owned(), ..edit(&initial) };
    let out = ssh.save(moved, Secret::new(b"new-secret-value".to_vec()), false, false, String::new()).await.unwrap();
    match out {
        Saved::Confirm { users, hidden } => {
            assert_eq!(hidden, 0);
            assert_eq!(users.len(), 1);
            assert_eq!((users[0].kind, users[0].id.as_str(), users[0].name.as_str()), ("database_connection", "db-race", "race-db"));
        }
        Saved::Done(_) => panic!("expected confirmation required"),
    }
    let after = fx.ssh.get(initial.id, String::new()).await.unwrap();
    assert_eq!(after.host, "host.test");
    assert_eq!(fx.records().await, records_before);
}
