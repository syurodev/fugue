//! `fugue.ssh.v1.SshConfigService` over the same rows, records and secrets as the Go host's
//! `internal/sshconn` (ssh.mdx): the configurations, the test of one, the trust of a host key and
//! the forwards other modules open through them. Secrets go to the secret store or stay in memory
//! by save mode; no answer, log or event carries one. Nothing read from the user's SSH files is
//! ever executed.
//!
//! The service trusts its caller: `rpc` lets only the app client in.

mod check;
mod client;
mod connect;
mod held;
mod import;
mod model;
mod remove;
mod rpc;
mod running;
mod save;
mod store;
mod tunnel;
mod ui;

#[cfg(test)]
#[path = "tests/mod.rs"]
pub(super) mod tests;

use std::ffi::OsString;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_secretstore::SecretStore;
use fugue_storage::Store;
use fugue_vault::{LockGuardId, Snapshot, State, Vault};
use tokio_util::sync::CancellationToken;

use self::held::{Held, Purpose};
use self::import::Imported;
use self::model::{invalid, Auth, Config, SaveMode, Scope, MAX_SECRET_BYTES};
use self::running::Tests;
use self::store::Body;
use self::tunnel::Tunnels;
use super::transcript::Masker;
use crate::config::LogLevel;
use crate::events::{Event, EventHub};
use crate::log::HostLogger;
pub(crate) use rpc::routes;
pub(crate) use ui::ui_module;

const TOPIC: &str = "ssh";

/// What the service is made over.
pub(crate) struct Ports {
    pub(crate) store: Arc<Store>,
    pub(crate) vault: Vault,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) logger: Arc<HostLogger>,
    pub(crate) mask: Arc<dyn Masker>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) ids: Arc<dyn IdGenerator>,
    /// The user's home directory, whose `.ssh/config` the importer reads; empty is unknown.
    pub(crate) home: PathBuf,
    /// The local account name, for `%u`.
    pub(crate) user: String,
    /// The socket of the user's ssh-agent; empty is none.
    pub(crate) agent_socket: PathBuf,
}

impl Ports {
    /// The ports of the running host; `env` is the environment it started with.
    pub(crate) fn host(
        store: &Arc<Store>,
        vault: &Vault,
        hub: &Arc<EventHub>,
        logger: &Arc<HostLogger>,
        mask: Arc<dyn Masker>,
        env: &[(OsString, OsString)],
    ) -> Self {
        let value = |name: &str| env.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone()).unwrap_or_default();
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        Self {
            store: Arc::clone(store),
            vault: vault.clone(),
            hub: Arc::clone(hub),
            logger: Arc::clone(logger),
            mask,
            ids: Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom))),
            clock,
            home: value("HOME").into(),
            user: value("USER").to_string_lossy().into_owned(),
            agent_socket: value("SSH_AUTH_SOCK").into(),
        }
    }
}

/// What `List` gives: while the vault is locked only id, name and scope.
pub(crate) enum Listing {
    Withheld(Vec<(String, String, Scope)>),
    Full(Vec<Config>),
}

pub(crate) struct SshConfigs {
    store: Arc<Store>,
    vault: Vault,
    secrets: SecretStore,
    hub: Arc<EventHub>,
    logger: Arc<HostLogger>,
    mask: Arc<dyn Masker>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    home: PathBuf,
    user: String,
    agent_socket: PathBuf,
    held: Arc<Held>,
    tunnels: Arc<Tunnels>,
    /// Cancelled, and replaced, by each vault lock.
    locked: Arc<Mutex<CancellationToken>>,
    /// One change at a time: the checks of a change hold while it is made.
    writes: tokio::sync::Mutex<()>,
    /// The tests that run.
    tests: Arc<Tests>,
    guard: LockGuardId,
}

impl Drop for SshConfigs {
    fn drop(&mut self) {
        self.vault.remove_lock_guard(self.guard);
        self.locked.lock().unwrap_or_else(PoisonError::into_inner).cancel();
        self.tunnels.stop_all();
        self.held.clear();
    }
}

/// The service, with its topic registered and its lock guard in place. Called once, at start.
pub(crate) fn open(ports: Ports) -> Result<Arc<SshConfigs>, Error> {
    let Ports { store, vault, hub, logger, mask, clock, ids, home, user, agent_socket } = ports;
    hub.register_app_only(TOPIC, crate::events::DEFAULT_RING_CAP, || Ok(b"{}".to_vec()))?;
    let (held, tunnels) = (Arc::new(Held::default()), Arc::new(Tunnels::default()));
    let locked = Arc::new(Mutex::new(CancellationToken::new()));
    let (dropped, closed, cancelled) = (Arc::clone(&held), Arc::clone(&tunnels), Arc::clone(&locked));
    let guard = vault.register_lock_guard(move |snapshot| {
        if snapshot.state != State::Unlocked {
            dropped.clear();
            // Both only cancel: a guard must not wait for anything.
            std::mem::take(&mut *cancelled.lock().unwrap_or_else(PoisonError::into_inner)).cancel();
            closed.stop_all();
        }
    });
    let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), Arc::clone(&clock), Arc::clone(&ids));
    let writes = tokio::sync::Mutex::new(());
    Ok(Arc::new(SshConfigs {
        store,
        vault,
        secrets,
        hub,
        logger,
        mask,
        clock,
        ids,
        home,
        user,
        agent_socket,
        held,
        tunnels,
        locked,
        writes,
        tests: Arc::default(),
        guard,
    }))
}

/// Bridges `Arc<SshConfigs>` to `fugue_database::SshConfigs` (forwarding needs `Arc<Self>`).
pub(crate) struct DatabaseSsh(Arc<SshConfigs>);

impl fugue_database::SshConfigs for DatabaseSsh {
    fn scope(
        &self,
        conn: &fugue_storage::rusqlite::Connection,
        config_id: &str,
        workspace_id: &str,
    ) -> Result<fugue_database::Scope, Error> {
        self.0.unlocked()?;
        let scope = store::load_visible(conn, config_id, workspace_id)?.scope()?;
        let kind = match scope.kind {
            model::ScopeKind::Global => fugue_database::ScopeKind::Global,
            model::ScopeKind::Workspace => fugue_database::ScopeKind::Workspace,
        };
        Ok(fugue_database::Scope { kind, workspace_id: scope.workspace_id })
    }

    fn forward<'a>(
        &'a self,
        config_id: &'a str,
        workspace_id: &'a str,
        host: &'a str,
        port: u16,
    ) -> fugue_database::Answer<'a, Result<fugue_database::TunnelForward, Error>> {
        let ssh = Arc::clone(&self.0);
        let (config_id, workspace_id, host) = (config_id.to_owned(), workspace_id.to_owned(), host.to_owned());
        Box::pin(async move {
            let fwd = ssh.forward(&config_id, &workspace_id, &host, u32::from(port)).await?;
            Ok(fugue_database::TunnelForward::new(fwd.address, fwd))
        })
    }
}

impl SshConfigs {
    /// Adapts this service for `fugue_database::Parts::ssh`.
    pub(crate) fn for_database(self: &Arc<Self>) -> Arc<dyn fugue_database::SshConfigs> {
        Arc::new(DatabaseSsh(Arc::clone(self)))
    }
}

/// Runs a change to its end even when its caller stops waiting: it must not stop between the
/// secret store and the row, or before the redactor has learnt the secret.
pub(crate) async fn finish<T: Send + 'static>(change: impl Future<Output = Result<T, Error>> + Send + 'static) -> Result<T, Error> {
    // The join error is dropped: it can hold the value of a panic.
    tokio::spawn(change).await.map_err(|_| Error::new(Code::Internal, "the ssh change stopped"))?
}

impl SshConfigs {
    /// Fails closed while the vault is locked, and gives the unlock it saw.
    fn unlocked(&self) -> Result<Snapshot, Error> {
        let snapshot = self.vault.snapshot();
        if snapshot.state != State::Unlocked {
            return Err(Error::new(Code::FailedPrecondition, "vault is locked"));
        }
        Ok(snapshot)
    }

    fn warn(&self, what: &str, error: &Error) {
        self.logger.log(LogLevel::Warn, &format!("{what}: {}", error.code()));
    }

    /// Tells the app clients that a configuration changed. No value of it is in the event.
    fn publish(&self, kind: &'static str, config_id: &str, workspace_id: &str) {
        #[derive(serde::Serialize)]
        struct Changed<'a> {
            config_id: &'a str,
            #[serde(skip_serializing_if = "str::is_empty")]
            workspace_id: &'a str,
        }
        let published = super::gojson::marshal(&Changed { config_id, workspace_id })
            .map_err(|_| Error::new(Code::Internal, "encode the ssh event"))
            .and_then(|payload| self.hub.publish(TOPIC, Event::new(kind, payload)).map(drop));
        if let Err(error) = published {
            self.warn("publish an ssh event", &error);
        }
    }

    fn with_secret(&self, mut config: Config, body: &Body) -> Config {
        config.has_secret = match config.save_mode {
            SaveMode::Forever => !body.secret_ref.is_empty(),
            SaveMode::UntilRestart => self.held.keeps(&config.id),
            SaveMode::Never => false,
        };
        config
    }

    /// The global configurations and, with a workspace id, that workspace's.
    pub(crate) async fn list(&self, workspace_id: String) -> Result<Listing, Error> {
        let vault = self.vault.clone();
        let locked = vault.snapshot().state != State::Unlocked;
        let (summaries, opened) = self
            .store
            .call(move |conn| {
                let rows = store::listed(conn, &workspace_id)?;
                if locked {
                    let summaries = rows.into_iter().map(|row| Ok((row.scope()?, row.id, row.name)));
                    let summaries = summaries.map(|row: Result<_, Error>| row.map(|(scope, id, name)| (id, name, scope)));
                    return Ok((summaries.collect::<Result<Vec<_>, _>>()?, Vec::new()));
                }
                let opened = rows.iter().map(|row| row.open(&vault)).collect::<Result<Vec<_>, _>>()?;
                Ok((Vec::new(), opened))
            })
            .await?;
        if locked {
            return Ok(Listing::Withheld(summaries));
        }
        Ok(Listing::Full(opened.into_iter().map(|(config, body)| self.with_secret(config, &body)).collect()))
    }

    /// One configuration, read and opened. A workspace's one is not found from another.
    async fn load(&self, id: String, workspace_id: String) -> Result<(Config, Body), Error> {
        let vault = self.vault.clone();
        self.store.call(move |conn| store::load_visible(conn, &id, &workspace_id)?.open(&vault)).await
    }

    pub(crate) async fn get(&self, id: String, workspace_id: String) -> Result<Config, Error> {
        self.unlocked()?;
        let (config, body) = self.load(id, workspace_id).await?;
        Ok(self.with_secret(config, &body))
    }

    /// Holds the passphrase or password of a `NEVER` configuration for the next connection
    /// attempt, two minutes at most. A lock drops it at once.
    pub(crate) async fn provide_secret(&self, id: String, workspace_id: String, secret: Secret<Vec<u8>>) -> Result<(), Error> {
        if secret.reveal().is_empty() || secret.reveal().len() > MAX_SECRET_BYTES {
            return Err(invalid("secret must be between 1 and 4096 bytes"));
        }
        let epoch = self.unlocked()?;
        // Held, so that a change of the configuration cannot fall between its check and the insert.
        let _one = self.writes.lock().await;
        let (config, _) = self.load(id, workspace_id).await?;
        if config.save_mode != SaveMode::Never || config.auth == Auth::Agent {
            return Err(invalid("only a configuration with save_mode NEVER takes a provided secret"));
        }
        // A lock waits for this, so it cannot leave the secret behind.
        self.vault.with_unlocked(&epoch, || {
            self.held.provide(&config.id, Purpose::of(&config), secret);
            Ok(())
        })
    }

    /// The hosts of `~/.ssh/config`, read-only. It saves nothing and runs nothing.
    pub(crate) async fn import_candidates(&self) -> Result<Imported, Error> {
        let (home, user) = (self.home.clone(), self.user.clone());
        let read = tokio::task::spawn_blocking(move || import::read(&home, &user));
        read.await.map_err(|_| Error::new(Code::Internal, "the ssh import stopped"))?
    }
}
