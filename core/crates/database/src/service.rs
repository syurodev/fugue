//! The service: what it is built from, the reads and the secrets held in memory.

use std::path::PathBuf;
use std::sync::Arc;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::redact::Secret;
use fugue_secretstore::{Owner, SecretStore};
use fugue_storage::rusqlite::Connection as Sqlite;
use fugue_storage::{db_error, Store};
use fugue_vault::{LockGuardId, State, Vault};
use tokio_util::task::task_tracker::TaskTrackerToken;
use tokio_util::task::TaskTracker;
use zeroize::Zeroizing;

use crate::catalog::cache::CatalogCache;
use crate::memory::{Memory, Pending, Slot};
use crate::model::{Auth, Connection, Draft, Listed, Listing, SaveMode, Secrets, Settings, SslChoice, MAX_SECRET_BYTES};
use crate::pool::Pools;
pub use crate::ports::{Host, SshConfigs};
use crate::purge::Purger;
use crate::records::{self, Body, Row, COLUMNS};
use crate::running::RunningTests;
use crate::save::same_endpoint;
use crate::session::Sessions;
use crate::url;
use crate::validate::invalid;

/// What [`Database::new`] is built from.
pub struct Parts {
    pub store: Arc<Store>,
    pub vault: Vault,
    /// Holds the `FOREVER` secrets, owner `database`.
    pub secrets: SecretStore,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    /// `None` while the host serves no SSH configuration: a connection that names one is refused.
    pub ssh: Option<Arc<dyn SshConfigs>>,
    pub host: Arc<dyn Host>,
    /// The user's home directory, for expanding `~/` in TLS certificate and key paths.
    pub home: PathBuf,
}

/// The fields a parsed URL gave, without its password, and the handle of that password.
pub struct ParsedUrl {
    /// Only what the URL said: no name, label or scope.
    pub draft: Draft,
    pub password_present: bool,
    /// Empty when there was no password.
    pub pending_id: String,
}

/// A connection that tunnels through an SSH configuration.
#[derive(Debug, PartialEq, Eq)]
pub struct ConfigUser {
    pub id: String,
    pub name: String,
}

/// The single write path for database connections.
///
/// A write runs to its end once it started, also when its future is dropped, so that a stored
/// password and its record never part ways. [`Database::close`] waits for them.
pub struct Database {
    pub(crate) parts: Parts,
    pub(crate) memory: Arc<Memory>,
    /// One change at a time.
    pub(crate) writes: tokio::sync::Mutex<()>,
    pub(crate) tasks: TaskTracker,
    pub(crate) running_tests: Arc<RunningTests>,
    pub(crate) pools: Arc<Pools>,
    pub(crate) sessions: Arc<Sessions>,
    pub(crate) catalog: Arc<CatalogCache>,
    pub(crate) agent_slots: Arc<tokio::sync::Semaphore>,
    purger: Purger,
    guard: LockGuardId,
    /// Runs once, between the admission of a write and its start.
    #[cfg(test)]
    pub(crate) admitted: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Runs once inside `open_pool`, after `secret()` and before `connect_once`.
    #[cfg(test)]
    pub(crate) pool_open_hook: tokio::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Per-instance holds pausing a save between commit and session/pool close.
    #[cfg(test)]
    pub(crate) save_pool_close_holds: crate::save::SaveHoldMap,
}

impl Database {
    /// Registers the vault lock guard, which drops the secrets held in memory.
    pub fn new(parts: Parts) -> Arc<Self> {
        let (memory, running_tests, pools) = (Arc::new(Memory::default()), Arc::new(RunningTests::default()), Pools::new());
        let (sessions, catalog) = (Sessions::new(), Arc::new(CatalogCache::default()));
        let (guarded, cancelling, closing_pools, closing_sessions, closing_catalog) =
            (Arc::clone(&memory), Arc::clone(&running_tests), Arc::clone(&pools), Arc::clone(&sessions), Arc::clone(&catalog));
        let guard = parts.vault.register_lock_guard(move |snapshot| {
            if snapshot.state != State::Unlocked {
                guarded.clear();
                cancelling.cancel_all();
                closing_sessions.on_vault_lock();
                closing_catalog.clear();
                closing_pools.on_vault_lock();
            }
        });
        Arc::new(Self {
            parts,
            memory,
            writes: tokio::sync::Mutex::default(),
            tasks: TaskTracker::new(),
            running_tests,
            pools,
            sessions,
            catalog,
            agent_slots: Arc::new(tokio::sync::Semaphore::new(crate::agent::AGENT_MAX_CONCURRENT)),
            purger: Purger::default(),
            guard,
            #[cfg(test)]
            admitted: std::sync::Mutex::default(),
            #[cfg(test)]
            pool_open_hook: tokio::sync::Mutex::default(),
            #[cfg(test)]
            save_pool_close_holds: std::sync::Mutex::default(),
        })
    }

    /// Waits for the writes under way, closes every pool and drops the secrets held in memory. No
    /// write, pool open or new secret is taken after.
    pub async fn close(&self) {
        self.running_tests.cancel_all();
        self.sessions.stop().await;
        self.catalog.clear();
        self.pools.stop().await;
        self.tasks.close();
        self.tasks.wait().await;
        self.memory.close();
        self.purger.stop();
    }

    #[cfg(test)]
    pub(crate) async fn run_pool_open_hook(&self) {
        let hook = self.pool_open_hook.lock().await.take();
        if let Some(hook) = hook {
            hook();
        }
    }

    pub(crate) fn require_open(&self) -> Result<(), Error> {
        if self.tasks.is_closed() {
            return Err(Error::new(Code::Unavailable, "the database service is closed"));
        }
        Ok(())
    }

    /// Admits one write: it is counted before the look at `closed`, so that a [`Database::close`]
    /// that runs now either refuses it or waits for it.
    pub(crate) fn admit(&self) -> Result<TaskTrackerToken, Error> {
        let admitted = self.tasks.token();
        self.require_open()?;
        Ok(admitted)
    }

    #[cfg(test)]
    pub(crate) fn run_admitted(&self) {
        let hook = self.admitted.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let Some(hook) = hook {
            hook();
        }
    }

    pub(crate) fn require_unlocked(&self) -> Result<fugue_vault::Snapshot, Error> {
        let snapshot = self.parts.vault.snapshot();
        if snapshot.state != State::Unlocked {
            return Err(locked());
        }
        Ok(snapshot)
    }

    /// Runs `work` on the database thread. A transaction it leaves open is rolled back.
    pub(crate) async fn db<T, F>(&self, work: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&mut Sqlite) -> Result<T, Error> + Send + 'static,
    {
        self.parts.store.call(work).await
    }

    /// Fills `has_password` and `has_key_password` from where the save mode keeps the secrets.
    pub(crate) fn with_secrets(memory: &Memory, mut c: Connection, body: &Body) -> Connection {
        (c.has_password, c.has_key_password) = match c.save_mode {
            SaveMode::Forever => (!body.password_ref.is_empty(), !body.key_password_ref.is_empty()),
            SaveMode::UntilRestart => (memory.has(&c.id, Slot::Password), memory.has(&c.id, Slot::KeyPassword)),
            SaveMode::Never => (false, false),
        };
        c
    }

    /// The connection of `id` as `workspace_id` sees it, with its sealed body.
    pub(crate) async fn load(&self, id: &str, workspace_id: &str) -> Result<(Connection, Body), Error> {
        let (vault, memory) = (self.parts.vault.clone(), Arc::clone(&self.memory));
        let (id, workspace_id) = (id.to_owned(), workspace_id.to_owned());
        self.db(move |conn| {
            let (c, body) = records::load_visible(conn, &id, &workspace_id)?.open(&vault)?;
            Ok((Self::with_secrets(&memory, c, &body), body))
        })
        .await
    }

    /// The global connections and, when `workspace_id` is set, that workspace's. While the vault
    /// is locked it gives only id, name and scope.
    pub async fn list(&self, workspace_id: &str) -> Result<Listing, Error> {
        let (vault, memory) = (self.parts.vault.clone(), Arc::clone(&self.memory));
        let workspace_id = workspace_id.to_owned();
        self.db(move |conn| {
            let sql = format!(
                "SELECT {COLUMNS} FROM database_connections \
                 WHERE scope_kind = 'global' OR (scope_kind = 'workspace' AND scope_id = ?1 AND scope_id <> '') \
                 ORDER BY scope_kind, name, connection_id"
            );
            let rows = select(conn, &sql, &workspace_id)?;
            if vault.snapshot().state != State::Unlocked {
                return Ok(Listing::Withheld(rows.iter().map(Row::summary).collect::<Result<_, _>>()?));
            }
            let open = |row: &Row| match row.open(&vault) {
                Ok((c, body)) => Ok(Listed::Open(Box::new(Self::with_secrets(&memory, c, &body)))),
                // A damaged record shows its name, so that it can be deleted.
                Err(_) if vault.snapshot().state == State::Unlocked => Ok(Listed::Damaged(row.summary()?)),
                Err(error) => Err(error),
            };
            Ok(Listing::Full(rows.iter().map(open).collect::<Result<_, Error>>()?))
        })
        .await
    }

    /// One connection. A workspace connection of another workspace is not found.
    pub async fn get(&self, id: &str, workspace_id: &str) -> Result<Connection, Error> {
        self.require_unlocked()?;
        Ok(self.load(id, workspace_id).await?.0)
    }

    /// The connections that tunnel through an SSH configuration, for the check before it is
    /// deleted: those `workspace_id` sees, and how many it does not.
    pub async fn config_users(&self, config_id: &str, workspace_id: &str) -> Result<(Vec<ConfigUser>, usize), Error> {
        let (config_id, workspace_id) = (config_id.to_owned(), workspace_id.to_owned());
        self.db(move |conn| {
            let sql = format!("SELECT {COLUMNS} FROM database_connections WHERE ssh_config_id = ?1 ORDER BY name, connection_id");
            let rows = select(conn, &sql, &config_id)?;
            let seen: Vec<ConfigUser> = rows
                .iter()
                .filter(|row| row.visible_in(&workspace_id))
                .map(|row| ConfigUser { id: row.id.clone(), name: row.name.clone() })
                .collect();
            let hidden = rows.len() - seen.len();
            Ok((seen, hidden))
        })
        .await
    }

    /// Reads a connection URL. Its password stays in memory under a handle, for five minutes and
    /// for the endpoint the URL named.
    pub async fn parse_url(&self, raw: &str) -> Result<ParsedUrl, Error> {
        let found = url::parse(raw)?;
        let draft = Draft {
            settings: Settings {
                host: found.host.clone(),
                database: found.database,
                user: found.user,
                ssl_ca_path: found.ssl_ca_path,
                ssl_cert_path: found.ssl_cert_path,
                ssl_key_path: found.ssl_key_path,
                warn_before_prod_writes: false,
                ..Settings::default()
            },
            engine: Some(found.engine),
            port: u32::from(found.port),
            ssl_mode: found.ssl_mode.map_or(SslChoice::Default, SslChoice::Mode),
            ..Draft::default()
        };
        let mut out = ParsedUrl { draft, password_present: false, pending_id: String::new() };
        if found.password.is_empty() {
            return Ok(out);
        }
        if found.password.len() > MAX_SECRET_BYTES {
            return Err(Error::new(Code::DatabaseInvalidURL, "the connection URL is not valid"));
        }
        // Held to the end: a close waits, and what is answered as held is held.
        let _admitted = self.admit()?;
        let epoch = self.require_unlocked()?;
        let handle = self.new_id("generate pending id")?;
        let pending = Pending {
            password: Secret::new(found.password.to_vec()),
            host: found.host,
            port: found.port,
            ssl_mode: found.ssl_mode,
            ssl_ca_path: out.draft.settings.ssl_ca_path.clone(),
        };
        // It may wait for minutes and be shown meanwhile: the mask learns it now.
        self.parts.host.secrets_held(vec![pending.password.clone()]).await;
        // Under the epoch of the check: a lock since then keeps nothing.
        let kept = self.parts.vault.with_unlocked(&epoch, || {
            self.memory.keep_pending(handle.clone(), pending, self.parts.clock.as_ref());
            Ok(())
        });
        kept.map_err(|_| locked())?;
        self.purger.arm(&self.memory, &self.parts.clock);
        out.password_present = true;
        out.pending_id = handle;
        Ok(out)
    }

    /// Hands the secrets of a `NEVER` connection to its next connection attempt.
    pub async fn provide_secret(&self, id: &str, workspace_id: &str, secrets: Secrets) -> Result<(), Error> {
        let (password, key_password) = (secrets.password, secrets.key_password);
        let lengths = [password.reveal().len(), key_password.reveal().len()];
        if lengths == [0, 0] || lengths.iter().any(|length| *length > MAX_SECRET_BYTES) {
            return Err(invalid("a secret must be between 1 and 4096 bytes"));
        }
        let _admitted = self.admit()?;
        let epoch = self.require_unlocked()?;
        // Not beside a save, which may be moving the connection elsewhere.
        let _one = self.writes.lock().await;
        let (c, _) = self.load(id, workspace_id).await?;
        if c.save_mode != SaveMode::Never || c.auth == Auth::None {
            return Err(invalid("only a connection with save_mode NEVER takes a provided secret"));
        }
        let held = [&password, &key_password].into_iter().filter(|secret| !secret.is_empty()).cloned().collect();
        self.parts.host.secrets_held(held).await;
        // Under the epoch of the check: a lock since then keeps nothing, and what a later unlock
        // holds is not touched.
        let kept = self.parts.vault.with_unlocked(&epoch, || {
            self.memory.provide(id, Slot::Password, password, self.parts.clock.as_ref());
            self.memory.provide(id, Slot::KeyPassword, key_password, self.parts.clock.as_ref());
            Ok(())
        });
        kept.map_err(|_| locked())?;
        self.purger.arm(&self.memory, &self.parts.clock);
        Ok(())
    }

    /// One secret of the stored connection `c`, from where its save mode keeps it. A provided one
    /// is given once. It is refused when the record no longer names the endpoint `c` names.
    pub(crate) async fn secret(&self, c: &Connection, slot: Slot) -> Result<Option<Zeroizing<Vec<u8>>>, Error> {
        // No save may move the connection between the look at its record and the secret.
        let _one = self.writes.lock().await;
        let (stored, body) = self.load(&c.id, &c.scope.workspace_id).await?;
        // The caller dials what its record names: a secret stored for elsewhere is not for it.
        if !same_endpoint(&stored, c) || !same_endpoint(c, &stored) {
            return Err(Error::new(Code::FailedPrecondition, "the database connection changed"));
        }
        let value = match stored.save_mode {
            SaveMode::Forever => {
                let reference = match slot {
                    Slot::Password => &body.password_ref,
                    Slot::KeyPassword => &body.key_password_ref,
                };
                if reference.is_empty() {
                    return Ok(None);
                }
                // Only the code: the cause is another module's text.
                let read = self.parts.secrets.open(Owner::Database, reference).await;
                Some(read.map_err(|e| Error::new(e.code(), "read database secret failed"))?)
            }
            SaveMode::UntilRestart => self.memory.kept(&c.id, slot),
            SaveMode::Never => self.memory.take_provided(&c.id, slot, self.parts.clock.as_ref()),
        };
        Ok(value.map(|value| Zeroizing::new(value.reveal().clone())))
    }

    /// At most `limit` of the secrets held in memory only, so that the host's mask can keep them.
    pub fn held_secrets(&self, limit: usize) -> Vec<Secret<Vec<u8>>> {
        let mut out = self.memory.values(limit);
        if out.len() < limit {
            out.extend(self.pools.held_secrets(limit - out.len()));
        }
        out
    }

    pub(crate) fn new_id(&self, what: &'static str) -> Result<String, Error> {
        self.parts.ids.new_id().map_err(|e| Error::wrap(Code::Internal, what, e))
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        self.sessions.abort();
        self.pools.abort();
        self.purger.stop();
        self.parts.vault.remove_lock_guard(self.guard);
    }
}

pub(crate) fn locked() -> Error {
    Error::new(Code::FailedPrecondition, "vault is locked")
}

fn select(conn: &Sqlite, sql: &str, value: &str) -> Result<Vec<Row>, Error> {
    let mut statement = conn.prepare(sql).map_err(|e| db_error("list database connections", e))?;
    let rows = statement.query_map([value], Row::read);
    rows.and_then(Iterator::collect).map_err(|e| db_error("list database connections", e))
}
