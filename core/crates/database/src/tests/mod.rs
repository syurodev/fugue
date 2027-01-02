//! A store in a private directory, a vault over the cheap keyring of the Go tests and fakes for
//! what the host does.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::{Clock, FakeClock, SystemClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{IdGenerator, OsRandom, RandomError, Sequence};
use fugue_platform::redact::Secret;
use fugue_secretstore::SecretStore;
use fugue_storage::{db_error, Store};
use fugue_vault::{KeyringStore, Vault};

use crate::{
    Answer, Auth, Connection, Database, Draft, Engine, Host, Parts, SaveInput, SaveMode, Scope, ScopeKind, Secrets, Settings, SshConfigs,
    TunnelForward,
};

mod agent_fake_pg;
mod agent_policy;
mod catalog_cache;
mod catalog_clean;
mod catalog_completion;
mod catalog_ddl;
mod certs;
mod certs_keys;
mod certs_keys_flows;
mod certs_verify;
mod epoch;
mod fake_mysql;
mod fake_mysql_auth;
mod fake_mysql_rsa;
mod fake_pg;
mod fake_pg_ext;
mod fake_pg_ext_actions;
mod fake_pg_ext_portal;
mod fake_pg_scram;
mod go_written;
mod guards;
mod history;
mod masking_gaps;
mod mysql_docker;
mod mysql_security;
mod mysql_security_more;
mod parity;
mod password_safety;
mod pg_docker;
mod pg_docker_agent;
mod pg_docker_browse;
mod pg_docker_catalog;
mod pg_docker_ddl;
mod pg_docker_ddl_extra;
mod pg_docker_export;
mod pg_docker_owner;
mod pg_docker_paging;
mod pg_security;
mod pool_bounds;
mod pool_fixes;
mod pool_rules;
mod review;
mod secrets;
mod service;
mod session_browse;
mod session_cells_tx;
mod session_count;
mod session_export;
mod session_export_format;
mod session_export_path_grant;
mod session_export_recovery;
mod session_export_stop;
mod session_fixes;
mod session_idle_close;
mod session_owner;
mod session_owner_cancel;
mod session_owner_grace;
mod session_paging;
mod session_paging_review;
mod session_paging_tx;
mod session_query;
mod session_review_fixes;
mod session_rules;
mod session_rules_more;
mod session_sources_ddl;
mod session_sources_ddl_extra;
mod ssh;

/// The minimum-cost keyring of the Go host's tests, so that an unlock does not take long.
const KEYRING: &str = include_str!("../../../../../internal/vault/testdata/keyring-cheap.json");
/// A password no answer, error or log may hold.
pub(crate) const CANARY: &str = "canary-password-9f3a";

struct MemoryKeyring;

impl KeyringStore for MemoryKeyring {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        Ok(Some(KEYRING.as_bytes().to_vec()))
    }

    fn create(&self, _: &[u8], _: &Weak<()>) -> Result<(), Error> {
        Err(Error::new(Code::Internal, "the test keyring is read only"))
    }
}

#[derive(Default)]
pub(crate) struct Recorder {
    /// Locks this vault at the next change of the stored secrets.
    pub(crate) lock_at_change: Mutex<Option<Vault>>,
    pub(crate) changes: AtomicUsize,
    /// What was given to the mask as held in memory only.
    pub(crate) held: Mutex<Vec<Vec<u8>>>,
    /// Runs once, when the next value is given to the mask.
    pub(crate) at_held: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Locks and unlocks this vault at the next change of the stored secrets.
    pub(crate) relock_at_change: Mutex<Option<Vault>>,
    /// Locks this vault at the next warning.
    pub(crate) lock_at_warning: Mutex<Option<Vault>>,
    pub(crate) warnings: Mutex<Vec<(&'static str, Code)>>,
}

impl Host for Recorder {
    fn secrets_changed(&self) -> Answer<'_, ()> {
        self.changes.fetch_add(1, Ordering::SeqCst);
        if let Some(vault) = self.lock_at_change.lock().unwrap().take() {
            vault.lock();
        }
        if let Some(vault) = self.relock_at_change.lock().unwrap().take() {
            vault.lock();
            unlock_elsewhere(&vault);
        }
        Box::pin(async {})
    }

    fn secrets_held(&self, values: Vec<Secret<Vec<u8>>>) -> Answer<'_, ()> {
        self.held.lock().unwrap().extend(values.iter().map(|value| value.reveal().clone()));
        if let Some(then) = self.at_held.lock().unwrap().take() {
            then();
        }
        Box::pin(async {})
    }

    fn warn(&self, what: &'static str, code: Code) {
        self.warnings.lock().unwrap().push((what, code));
        if let Some(vault) = self.lock_at_warning.lock().unwrap().take() {
            vault.lock();
        }
    }
}

/// Unlocks from a port of the database, which is not async and may be on any thread.
pub(crate) fn unlock_elsewhere(vault: &Vault) {
    let vault = vault.clone();
    let unlock = move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(vault.unlock(secret("master-pw"))).unwrap();
    };
    std::thread::spawn(unlock).join().unwrap();
}

/// Which of the database's ports locks the vault at its next use.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Spring {
    Clock,
    Id,
}

/// The clock and the ids of the database, which can lock the vault in the middle of a call.
pub(crate) struct Trap {
    clock: Arc<FakeClock>,
    ids: Sequence,
    vault: Vault,
    armed: Mutex<Option<Spring>>,
    /// Runs once, after the lock a spring took.
    pub(crate) after_lock: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Trap {
    pub(crate) fn arm(&self, spring: Spring) {
        *self.armed.lock().unwrap() = Some(spring);
    }

    fn spring(&self, spring: Spring) {
        if self.armed.lock().unwrap().take_if(|armed| *armed == spring).is_some() {
            self.vault.lock();
            if let Some(then) = self.after_lock.lock().unwrap().take() {
                then();
            }
        }
    }
}

impl Clock for Trap {
    fn now(&self) -> SystemTime {
        self.spring(Spring::Clock);
        Clock::now(self.clock.as_ref())
    }
}

impl IdGenerator for Trap {
    fn new_id(&self) -> Result<String, RandomError> {
        self.spring(Spring::Id);
        self.ids.new_id()
    }
}

/// `ssh-global` is global, `ssh-w1` belongs to workspace `w1` and `ssh-broken` fails.
struct FakeSsh;

impl SshConfigs for FakeSsh {
    fn scope(&self, _conn: &fugue_storage::rusqlite::Connection, config_id: &str, workspace_id: &str) -> Result<Scope, Error> {
        match config_id {
            "ssh-global" => Ok(global()),
            "ssh-w1" if workspace_id == "w1" => Ok(workspace("w1")),
            "ssh-broken" => Err(Error::new(Code::Unavailable, "the ssh service said something about a host")),
            _ => Err(Error::new(Code::SSHNotFound, "no such configuration")),
        }
    }

    fn forward<'a>(
        &'a self,
        _config_id: &'a str,
        _workspace_id: &'a str,
        _host: &'a str,
        _port: u16,
    ) -> Answer<'a, Result<TunnelForward, Error>> {
        Box::pin(async { Err(Error::new(Code::SSHConnectFailed, "fake ssh has no tunnel")) })
    }
}

static DIRS: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Fixture {
    dir: PathBuf,
    pub(crate) store: Arc<Store>,
    pub(crate) vault: Vault,
    pub(crate) clock: Arc<FakeClock>,
    pub(crate) secrets: SecretStore,
    pub(crate) host: Arc<Recorder>,
    pub(crate) trap: Arc<Trap>,
    pub(crate) db: Arc<Database>,
}

impl Fixture {
    /// Unlocked, with an SSH side.
    pub(crate) async fn new() -> Self {
        let fixture = Self::locked(Some(Arc::new(FakeSsh)));
        fixture.unlock().await;
        fixture
    }

    pub(crate) fn locked(ssh: Option<Arc<dyn SshConfigs>>) -> Self {
        let n = DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fugue-database-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
        let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_millis(1_793_613_600_500)));
        let vault = Vault::new(MemoryKeyring, &Sequence::new("vault"), Arc::new(OsRandom), clock.clone()).unwrap();
        let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), clock.clone(), Arc::new(Sequence::new("secret")));
        let host = Arc::new(Recorder::default());
        let trap = Arc::new(Trap {
            clock: clock.clone(),
            ids: Sequence::new("id"),
            vault: vault.clone(),
            armed: Mutex::default(),
            after_lock: Mutex::default(),
        });
        let db = Database::new(Parts {
            store: Arc::clone(&store),
            vault: vault.clone(),
            secrets: secrets.clone(),
            clock: trap.clone(),
            ids: trap.clone(),
            random: Arc::new(OsRandom),
            ssh,
            host: host.clone(),
            home: PathBuf::new(),
        });
        Self { dir, store, vault, clock, secrets, host, trap, db }
    }

    pub(crate) async fn unlock(&self) {
        self.vault.unlock(Secret::new(b"master-pw".to_vec())).await.unwrap();
    }

    pub(crate) async fn run(&self, statement: String) {
        self.store.call(move |conn| conn.execute_batch(&statement).map_err(|e| db_error("test statement", e))).await.unwrap();
    }

    pub(crate) async fn number(&self, query: impl Into<String>) -> i64 {
        let query = query.into();
        self.store.call(move |conn| conn.query_row(&query, [], |r| r.get(0)).map_err(|e| db_error("test query", e))).await.unwrap()
    }

    pub(crate) fn clock_now(&self) -> std::time::SystemTime {
        fugue_platform::clock::Clock::now(self.clock.as_ref())
    }

    pub(crate) async fn save(&self, draft: Draft, password: &str) -> Result<Connection, Error> {
        let secrets = Secrets { password: secret(password), ..Secrets::default() };
        self.db.save(SaveInput { draft, secrets, ..SaveInput::default() }).await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub(crate) fn secret(text: &str) -> Secret<Vec<u8>> {
    Secret::new(text.as_bytes().to_vec())
}

pub(crate) fn global() -> Scope {
    Scope { kind: ScopeKind::Global, workspace_id: String::new() }
}

fn workspace(id: &str) -> Scope {
    Scope { kind: ScopeKind::Workspace, workspace_id: id.to_owned() }
}

/// A complete global PostgreSQL draft whose password is kept in the secret store.
pub(crate) fn draft(name: &str) -> Draft {
    Draft {
        settings: Settings {
            name: name.to_owned(),
            host: "db.example".to_owned(),
            user: "app".to_owned(),
            env_label: "dev".to_owned(),
            ..Settings::default()
        },
        engine: Some(Engine::Postgres),
        auth: Some(Auth::UserPassword),
        save_mode: Some(SaveMode::Forever),
        scope_kind: Some(ScopeKind::Global),
        ..Draft::default()
    }
}

/// The draft that updates `c` without changing it.
pub(crate) fn draft_of(c: &Connection) -> Draft {
    Draft {
        id: c.id.clone(),
        settings: c.settings.clone(),
        engine: Some(c.engine),
        port: u32::from(c.port),
        auth: Some(c.auth),
        save_mode: Some(c.save_mode),
        ssl_mode: crate::SslChoice::Mode(c.ssl_mode),
        scope_kind: Some(c.scope.kind),
        workspace_id: c.scope.workspace_id.clone(),
    }
}

pub(crate) fn code<T>(result: Result<T, Error>) -> Code {
    result.err().map(|error| error.code()).unwrap()
}
