//! `Save` of `service.go`: every check first, then the secret, then the row; the save mode decides
//! where the passphrase or password goes (SSH-03).

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_secretstore::{Owner, Scope as SecretScope};
use fugue_storage::{db_error, erase_log};
use fugue_vault::Snapshot;

use super::held::Purpose;
use super::model::{invalid, normalize, Auth, Config, Draft, SaveMode, ScopeKind, MAX_CONFIGS, MAX_SECRET_BYTES};
use super::store::{self, Body};
use super::SshConfigs;

/// The note of the records in the secret store.
const RECORD_NOTE: &str = "Used by an SSH configuration";

/// What is done with the secret of a save.
struct Plan {
    /// Written to the secret store.
    put: Option<Secret<Vec<u8>>>,
    /// Kept in memory.
    keep: Option<Secret<Vec<u8>>>,
    forget: bool,
    /// A stored record to remove after the commit.
    delete_ref: String,
    /// The reference the row records.
    secret_ref: String,
}

/// Whether the secret of `old` must not serve `new`: it would answer another method, or go to a
/// server the owner did not give it for. The Go host keeps it. A passphrase opens a file and goes to
/// no server, so a new address keeps it.
pub(super) fn outdated(old: &Body, new: &Config) -> bool {
    Purpose::of_row(old) != Purpose::of(new)
}

fn plan(config: &Config, secret: Secret<Vec<u8>>, clear: bool, previous: Option<&Body>) -> Result<Plan, Error> {
    let given = !secret.reveal().is_empty();
    if secret.reveal().len() > MAX_SECRET_BYTES {
        return Err(invalid("secret must be at most 4096 bytes"));
    }
    if given && clear {
        return Err(invalid("secret and clear_secret cannot be combined"));
    }
    if given && config.auth == Auth::Agent {
        return Err(invalid("ssh-agent authentication takes no secret"));
    }
    let mut plan = Plan { put: None, keep: None, forget: false, delete_ref: String::new(), secret_ref: String::new() };
    let stored = previous.map(|body| body.secret_ref.clone()).unwrap_or_default();
    let stale = !given && previous.is_some_and(|old| outdated(old, config));
    if clear || config.auth == Auth::Agent || config.save_mode == SaveMode::Never {
        (plan.delete_ref, plan.forget) = (stored, true);
    } else if config.save_mode == SaveMode::UntilRestart {
        (plan.delete_ref, plan.forget) = (stored, stale);
        plan.keep = given.then_some(secret);
    } else {
        plan.forget = true;
        if given {
            (plan.put, plan.delete_ref) = (Some(secret), stored);
        } else if stale {
            plan.delete_ref = stored;
        } else {
            plan.secret_ref = stored;
        }
    }
    Ok(plan)
}

/// Each save that brings a secret writes a record of its own, never the one the row names, so that a
/// save that fails leaves the row and its secret as they were. The first is named as the Go host
/// names it, a later one after the record it replaces.
fn record_name(config_id: &str, previous_ref: &str) -> String {
    let after: String = previous_ref.chars().rev().filter(char::is_ascii_alphanumeric).take(12).collect();
    if after.is_empty() {
        format!("ssh.{config_id}")
    } else {
        format!("ssh.{config_id}.{after}")
    }
}

impl SshConfigs {
    fn now(&self) -> Duration {
        self.clock.now().duration_since(UNIX_EPOCH).unwrap_or_default()
    }

    /// Creates a configuration, when its id is empty, or updates one.
    pub(crate) async fn save(self: &Arc<Self>, draft: Draft, secret: Secret<Vec<u8>>, clear: bool) -> Result<Config, Error> {
        let config = normalize(draft)?;
        let epoch = self.unlocked()?;
        let this = Arc::clone(self);
        super::finish(async move { this.save_checked(config, secret, clear, epoch).await }).await
    }

    async fn save_checked(&self, config: Config, secret: Secret<Vec<u8>>, clear: bool, epoch: Snapshot) -> Result<Config, Error> {
        let _one = self.writes.lock().await;
        let is_new = config.id.is_empty();
        let (mut config, previous) = self.prepare(config).await?;
        let previous_ref = previous.as_ref().map(|body| body.secret_ref.clone()).unwrap_or_default();
        let secret_changed = !secret.is_empty() || clear;
        let mut plan = plan(&config, secret, clear, previous.as_ref())?;
        // Only what the host trusted for this address stays.
        let same_address = |body: &&Body| body.host == config.host && body.port == config.port;
        config.trusted_host_keys = previous.as_ref().filter(same_address).map(|body| body.trusted_host_keys.clone()).unwrap_or_default();

        let mut written = false;
        if let Some(value) = plan.put.take() {
            plan.secret_ref = self.put_secret(&config, value, &previous_ref).await?;
            written = true;
        }
        let mut body = Body::of(&config);
        body.secret_ref.clone_from(&plan.secret_ref);
        if let Err(error) = self.commit(is_new, config.clone(), body.clone(), epoch.clone()).await {
            // The record of this save only: the row still names the one before.
            if written && plan.secret_ref != previous_ref {
                self.delete_secret(&plan.secret_ref).await;
            }
            return Err(error);
        }

        // What was provided was for the configuration as it was.
        self.held.drop_provided(&config.id);
        if plan.forget {
            self.held.forget(&config.id);
        }
        if let Some(value) = plan.keep {
            // A lock and unlock since the save began drops it: the guard ran before it was here.
            let kept = self.vault.with_unlocked(&epoch, || {
                self.held.keep(&config.id, Purpose::of(&config), value);
                Ok(())
            });
            if kept.is_err() {
                self.held.forget(&config.id);
            }
        }
        if !plan.delete_ref.is_empty() && plan.delete_ref != plan.secret_ref {
            self.delete_secret(&plan.delete_ref).await;
        }
        // An open client, and a test that runs, were made from the old values.
        if previous.is_some_and(|previous| secret_changed || connection_changed(&previous, &body)) {
            self.tunnels.stop_using(&config.id);
            self.tests.stop_using(&config.id);
        }
        config = self.with_secret(config, &body);
        // Here, and not by the caller, who may have gone.
        self.publish("config_saved", &config.id, &config.scope.workspace_id);
        Ok(config)
    }

    /// Loads or numbers the configuration and checks its name and jump. The body is that of the
    /// stored one, for an update.
    async fn prepare(&self, mut config: Config) -> Result<(Config, Option<Body>), Error> {
        let (vault, ids, now) = (self.vault.clone(), Arc::clone(&self.ids), self.now());
        self.store
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin save ssh configuration", e))?;
                let previous = if config.id.is_empty() {
                    if store::count_in_scope(&tx, &config.scope)? >= MAX_CONFIGS {
                        return Err(invalid("the scope already holds the maximum number of configurations"));
                    }
                    config.id = ids.new_id().map_err(|e| Error::wrap(Code::Internal, "generate ssh configuration id", e))?;
                    config.created_at = now;
                    None
                } else {
                    let workspace = config.scope.workspace_id.as_str();
                    let row = store::load_visible(&tx, &config.id, workspace)?;
                    if row.scope()? != config.scope {
                        return Err(invalid("the scope of a configuration cannot change"));
                    }
                    let (old, body) = row.open(&vault)?;
                    config.created_at = old.created_at;
                    Some(body)
                };
                config.updated_at = now;
                if store::name_taken(&tx, &config.scope, &config.name, &config.id)? {
                    return Err(name_taken());
                }
                store::check_jump(&tx, &config.id, &config.scope, &config.proxy_jump_id)?;
                Ok((config, previous))
            })
            .await
    }

    async fn commit(&self, is_new: bool, config: Config, body: Body, epoch: Snapshot) -> Result<(), Error> {
        let vault = self.vault.clone();
        self.store
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin write ssh configuration", e))?;
                let write = if is_new { store::insert } else { store::update };
                write(&tx, &vault, &config, &body)?;
                vault.with_unlocked(&epoch, || tx.commit().map_err(|e| db_error("commit save ssh configuration", e)))?;
                // What this overwrote leaves the log too, now or at a later call.
                let _owed = erase_log(conn);
                Ok(())
            })
            .await
    }

    /// Writes a record for this save, and gives its id.
    async fn put_secret(&self, config: &Config, value: Secret<Vec<u8>>, previous_ref: &str) -> Result<String, Error> {
        let scope = match config.scope.kind {
            ScopeKind::Global => SecretScope::global(),
            ScopeKind::Workspace => SecretScope::workspace(&config.scope.workspace_id),
        };
        let name = record_name(&config.id, previous_ref);
        let meta = self.secrets.put_owned(Owner::Ssh, scope, &name, RECORD_NOTE, value).await;
        // Only the code: the cause is another part's text and does not travel next to a secret.
        let meta = meta.map_err(|e| Error::new(e.code(), "store ssh secret failed"))?;
        self.learn_secrets().await;
        Ok(meta.secret_id)
    }

    pub(super) async fn delete_secret(&self, secret_id: &str) {
        match self.secrets.delete_owned(Owner::Ssh, secret_id).await {
            Ok(()) => self.learn_secrets().await,
            Err(error) if error.code() == Code::StoreRecordNotFound => {}
            Err(error) => self.warn("delete ssh secret", &error),
        }
    }

    /// The redactor learns the stored values again. Until it has, it withholds everything.
    async fn learn_secrets(&self) {
        if let Err(error) = self.mask.reread().await {
            self.warn("read the protected values", &error);
        }
    }
}

/// A change to what a client is made from; a new name is not one.
fn connection_changed(old: &Body, new: &Body) -> bool {
    (&old.host, old.port, &old.user, old.auth) != (&new.host, new.port, &new.user, new.auth)
        || (&old.key_path, old.save_mode, &old.proxy_jump_id) != (&new.key_path, new.save_mode, &new.proxy_jump_id)
}

pub(super) fn name_taken() -> Error {
    Error::new(Code::SSHNameTaken, "another configuration in this scope already uses this name")
}
