//! The service over a real store and vault in a directory of the test, with a clock that the
//! test moves. No server, key or SSH file of this machine is used.

mod binding;
mod bounds;
mod changes;
mod confirm;
mod connect;
mod go_written;
mod hostkeys;
mod import;
mod links;
mod operations;
pub(super) mod refusing;
mod secrets;
pub(in crate::services) mod server;
mod tunnel;
mod ui;

use std::borrow::Cow;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::FakeClock;
use fugue_platform::errcode::Code;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_storage::{db_error, Store};
use fugue_transcript::Redactor;
use fugue_vault::{SqlKeyringStore, Vault};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::model::{Auth, Config, Draft, SaveMode, ScopeKind};
use super::*;

/// The minimum-cost keyring of the Go host's tests, so that an unlock does not take long.
const KEYRING: &str = include_str!("../../../../../../../internal/vault/testdata/keyring-cheap.json");
const PASSWORD: &str = "master-pw";
const WORKSPACE: &str = "workspace-1";

/// Counts how often the redactor is told to read the stored values again.
#[derive(Default)]
struct Counting(AtomicU64);

impl Redactor for Counting {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

impl Masker for Counting {
    fn generation(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    fn reread(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        async { Ok(()) }.boxed()
    }
}

struct Fixture {
    dir: PathBuf,
    store: Arc<Store>,
    vault: Vault,
    mask: Arc<Counting>,
    ssh: Arc<SshConfigs>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    async fn new() -> Self {
        Self::with_agent(PathBuf::new()).await
    }

    async fn with_agent(agent_socket: PathBuf) -> Self {
        Self::over(agent_socket, None).await
    }

    /// Over a new database with the cheap keyring, or over `database`, which has its own.
    async fn over(agent_socket: PathBuf, database: Option<&[u8]>) -> Self {
        static DIRS: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("fugue-ssh-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        for name in ["", "data", "home"] {
            fs::DirBuilder::new().mode(0o700).create(dir.join(name)).unwrap();
        }
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_millis(1_793_613_600_123)));
        if let Some(bytes) = database {
            let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join("data/fugue.db")).unwrap();
            file.write_all(bytes).unwrap();
        }
        let store = Arc::new(Store::open(&dir.join("data"), clock.as_ref(), &Sequence::new("host")).unwrap());
        if database.is_none() {
            store
                .call(|conn| {
                    conn.execute("INSERT INTO vault_meta (id, data) VALUES ('keyring', ?)", [KEYRING.as_bytes()])
                        .map_err(|e| db_error("seed the keyring", e))
                })
                .await
                .unwrap();
        }
        let keyring = SqlKeyringStore::new(Arc::clone(&store));
        let vault = Vault::new(keyring, &Sequence::new("vault"), Arc::new(OsRandom), Arc::clone(&clock)).unwrap();
        vault.unlock(Secret::new(PASSWORD.into())).await.unwrap();
        let mask = Arc::new(Counting::default());
        let ssh = open(Ports {
            store: Arc::clone(&store),
            vault: vault.clone(),
            hub: EventHub::new("boot".to_owned()),
            logger: Arc::new(HostLogger::open(&dir.join("data"), 0, LogLevel::Debug).unwrap()),
            mask: Arc::clone(&mask) as Arc<dyn Masker>,
            clock,
            ids: Arc::new(Sequence::new("ssh")),
            home: dir.join("home"),
            user: "me".to_owned(),
            agent_socket,
        })
        .unwrap();
        Self { dir, store, vault, mask, ssh }
    }

    async fn unlock(&self) {
        self.vault.unlock(Secret::new(PASSWORD.into())).await.unwrap();
    }

    async fn save(&self, draft: Draft) -> Result<Config, Error> {
        self.save_with(draft, "").await
    }

    async fn save_with(&self, draft: Draft, secret: &str) -> Result<Config, Error> {
        match self.ssh.save(draft, Secret::new(secret.into()), false, false, String::new()).await? {
            super::save::Saved::Done(config) => Ok(*config),
            super::save::Saved::Confirm { .. } => panic!("unexpected confirmation required"),
        }
    }

    /// Runs one statement on the database behind the service.
    async fn sql(&self, sql: &'static str, values: Vec<String>) {
        self.store
            .call(move |conn| {
                let values = fugue_storage::rusqlite::params_from_iter(values);
                conn.execute(sql, values).map_err(|e| db_error("run the test statement", e))
            })
            .await
            .unwrap();
    }

    /// Every stored secret record: name and owner.
    async fn records(&self) -> Vec<(String, String)> {
        self.store
            .call(|conn| {
                let fail = |e| db_error("read the records", e);
                let mut statement = conn.prepare("SELECT name, owner FROM secret_records ORDER BY name").map_err(fail)?;
                let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).map_err(fail)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(fail)
            })
            .await
            .unwrap()
    }
}

/// A valid password configuration named `name` in the global scope.
fn draft(name: &str) -> Draft {
    Draft {
        name: name.to_owned(),
        host: "host.test".to_owned(),
        user: "deploy".to_owned(),
        auth: Some(Auth::Password),
        save_mode: Some(SaveMode::Forever),
        scope_kind: Some(ScopeKind::Global),
        ..Draft::default()
    }
}

fn in_workspace(name: &str, workspace_id: &str) -> Draft {
    Draft { scope_kind: Some(ScopeKind::Workspace), workspace_id: workspace_id.to_owned(), ..draft(name) }
}

/// The stored configuration as a draft of an update.
fn edit(config: &Config) -> Draft {
    Draft {
        id: config.id.clone(),
        name: config.name.clone(),
        host: config.host.clone(),
        port: config.port,
        user: config.user.clone(),
        auth: Some(config.auth),
        key_path: config.key_path.clone(),
        save_mode: Some(config.save_mode),
        proxy_jump_id: config.proxy_jump_id.clone(),
        scope_kind: Some(config.scope.kind),
        workspace_id: config.scope.workspace_id.clone(),
    }
}

fn refused<T>(result: Result<T, Error>, code: Code, message: &str) {
    let Err(error) = result else { panic!("accepted, not refused with {message}") };
    let (got, said) = fugue_platform::errcode::expose(&error);
    assert_eq!((got, said.as_str()), (code, message));
}
