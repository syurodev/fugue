//! Save: Go's `save.go`, in its order. The secret store opens transactions of its own, so secrets
//! are written before the record and removed after it. A change commits only under the unlock it
//! was accepted in.

use std::future::Future;
use std::sync::Arc;
use std::time::SystemTime;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::redact::Secret;
use fugue_secretstore::{Owner, Scope as SecretScope};
use fugue_storage::rusqlite::Connection as Sqlite;
use fugue_storage::{db_error, erase_log};
use fugue_vault::Snapshot;

use crate::memory::Slot;
use crate::model::{Auth, Connection, SaveInput, SaveMode, ScopeKind, MAX_CONNECTIONS, MAX_SECRET_BYTES};
use crate::records::{self, commit_under, Body};
use crate::service::{locked, Database, SshConfigs};
use crate::time::{from_millis, millis};
use crate::validate::{invalid, normalize};

const SECRET_NOTE: &str = "Used by a database connection";

type Value = Secret<Vec<u8>>;

/// What a save decides about one secret before it writes anything.
struct Plan {
    slot: Slot,
    /// Written to the secret store.
    put: Value,
    /// Kept in memory.
    keep: Value,
    forget: bool,
    /// The stored secret removed after the record is written.
    delete: String,
    /// What the record names.
    reference: String,
    /// What the record named before.
    previous: String,
}

/// `unwanted` says the connection takes no such secret (auth none, or no client key).
fn plan(slot: Slot, mode: SaveMode, secret: Value, clear: bool, unwanted: bool, previous: String) -> Result<Plan, Error> {
    let given = !secret.is_empty();
    if given && clear {
        return Err(invalid("a secret and its clear flag cannot be combined"));
    }
    if given && unwanted {
        return Err(invalid("this connection takes no such secret"));
    }
    let empty = Value::default;
    let reference = previous.clone();
    let mut p = Plan { slot, put: empty(), keep: empty(), forget: false, delete: String::new(), reference, previous };
    if clear || unwanted || mode == SaveMode::Never {
        p.delete = std::mem::take(&mut p.reference);
        p.forget = true;
    } else if mode == SaveMode::UntilRestart {
        p.delete = std::mem::take(&mut p.reference);
        p.keep = secret;
    } else {
        p.forget = true;
        p.put = secret;
    }
    Ok(p)
}

pub(crate) fn name_taken() -> Error {
    Error::new(Code::DatabaseNameTaken, "another connection in this scope already uses this name")
}

fn password_expired() -> Error {
    Error::new(Code::DatabasePasswordExpired, "the password from the parsed URL is no longer held")
}

/// Whether the secrets of `old` may follow to `new`: the same engine, host, port, user,
/// authentication, tunnel, CA and client certificate files, and an SSL mode that verifies at
/// least as much (Go's `sameEndpoint`, and the authentication).
pub(crate) fn same_endpoint(new: &Connection, old: &Connection) -> bool {
    let (n, o) = (&new.settings, &old.settings);
    new.engine == old.engine
        && (&n.host, new.port, &n.user, new.auth) == (&o.host, old.port, &o.user, old.auth)
        && (&n.ssh_config_id, &n.ssl_ca_path, &n.ssl_cert_path, &n.ssl_key_path)
            == (&o.ssh_config_id, &o.ssl_ca_path, &o.ssl_cert_path, &o.ssl_key_path)
        && new.ssl_mode >= old.ssl_mode
}

/// What a save found under the id it updates.
#[derive(Default)]
struct Previous {
    /// The secrets the record names.
    references: [String; 2],
    /// The connection now points elsewhere than they were stored for.
    moved: bool,
}

/// The time as it is stored.
fn now(clock: &dyn Clock) -> SystemTime {
    from_millis(millis(clock.now()))
}

/// The id and the times of a new connection, if its scope has room.
pub(crate) fn prepare_new(conn: &Sqlite, ids: &dyn IdGenerator, clock: &dyn Clock, c: &mut Connection) -> Result<(), Error> {
    if records::count_in_scope(conn, &c.scope)? >= MAX_CONNECTIONS {
        return Err(invalid("the scope already holds the maximum number of connections"));
    }
    c.id = ids.new_id().map_err(|e| Error::wrap(Code::Internal, "generate database connection id", e))?;
    c.created_at = now(clock);
    c.updated_at = c.created_at;
    Ok(())
}

/// A connection may name a configuration its scope sees, and a global one only a global one.
/// Called inside the save's SQLite transactions so a concurrent SSH delete cannot slip past.
pub(crate) fn check_ssh(ssh: Option<&dyn SshConfigs>, conn: &Sqlite, c: &Connection) -> Result<(), Error> {
    let id = &c.settings.ssh_config_id;
    if id.is_empty() {
        return Ok(());
    }
    let Some(ssh) = ssh else { return Err(invalid("ssh configurations are unavailable")) };
    let scope = match ssh.scope(conn, id, &c.scope.workspace_id) {
        Ok(scope) => scope,
        Err(e) if e.code() == Code::SSHNotFound => return Err(invalid("the ssh configuration does not exist in this scope")),
        Err(e) if e.code() == Code::FailedPrecondition => return Err(locked()),
        Err(e) => return Err(Error::new(e.code(), "check ssh configuration failed")),
    };
    if c.scope.kind == ScopeKind::Global && scope.kind != ScopeKind::Global {
        return Err(invalid("a global connection may use only a global ssh configuration"));
    }
    Ok(())
}

impl Database {
    /// Runs a write to its end, also when the caller stops waiting.
    pub(crate) async fn write<T: Send + 'static>(&self, work: impl Future<Output = Result<T, Error>> + Send + 'static) -> Result<T, Error> {
        let _admitted = self.admit()?;
        #[cfg(test)]
        self.run_admitted();
        self.tasks.spawn(work).await.map_err(|_| Error::new(Code::Internal, "a database connection write stopped"))?
    }

    /// Creates or updates a connection. The secrets follow the save mode: `FOREVER` writes the
    /// secret store, `UNTIL_RESTART` keeps them in memory, `NEVER` drops them.
    pub async fn save(self: &Arc<Self>, input: SaveInput) -> Result<Connection, Error> {
        let this = Arc::clone(self);
        self.write(async move { this.save_now(input).await }).await
    }

    async fn save_now(&self, input: SaveInput) -> Result<Connection, Error> {
        let SaveInput { draft, secrets, clear_password, clear_key_password, pending_id } = input;
        let c = normalize(&draft)?;
        let epoch = self.require_unlocked()?;
        // Before the parsed password is taken, which one save gets.
        if [&secrets.password, &secrets.key_password].iter().any(|secret| secret.reveal().len() > MAX_SECRET_BYTES) {
            return Err(invalid("a secret must be at most 4096 bytes"));
        }
        self.save_checked(c, secrets.password, secrets.key_password, [clear_password, clear_key_password], pending_id, epoch).await
    }

    async fn save_checked(
        &self,
        c: Connection,
        mut password: Value,
        key_password: Value,
        clear: [bool; 2],
        pending_id: String,
        epoch: Snapshot,
    ) -> Result<Connection, Error> {
        let _one = self.writes.lock().await;
        // A save that waited across a lock changes nothing, not even for a moment.
        self.parts.vault.with_unlocked(&epoch, || Ok(()))?;
        let is_new = c.id.is_empty();
        let (c, previous) = self.prepare(c).await?;
        let no_auth = c.auth == Auth::None;
        // Every check of the request comes before anything changes. A connection that moves keeps
        // none of its secrets.
        let [previous_password, previous_key] = if previous.moved { Default::default() } else { previous.references.clone() };
        let key_plan =
            plan(Slot::KeyPassword, c.save_mode, key_password, clear[1], no_auth || c.settings.ssl_key_path.is_empty(), previous_key)?;
        if !no_auth && password.is_empty() && !clear[0] && !pending_id.is_empty() {
            // Checked after prepare and key_plan so a refused name or key secret does not spend it.
            password = self.memory.take_pending(&pending_id, &c, self.parts.clock.as_ref())?.ok_or_else(password_expired)?;
        }
        let password_plan = plan(Slot::Password, c.save_mode, password, clear[0], no_auth, previous_password)?;
        let mut plans = [password_plan, key_plan];
        if previous.moved {
            self.detach(&c, previous.references, &epoch).await?;
        }
        if let Err(error) = self.put_secrets(&c, &mut plans).await {
            self.discard(&plans).await;
            return Err(error);
        }
        let body = Body::of(&c, plans[0].reference.clone(), plans[1].reference.clone());
        let (vault, accepted, ssh) = (self.parts.vault.clone(), epoch.clone(), self.parts.ssh.clone());
        let written = self
            .db(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin write database connection", e))?;
                check_ssh(ssh.as_deref(), &tx, &c)?;
                if is_new {
                    records::insert(&tx, &vault, &c, &body)?;
                } else {
                    records::update(&tx, &vault, &c, &body)?;
                }
                commit_under(tx, &vault, &accepted, "commit save database connection")?;
                // What this overwrote leaves the log too, now or at a later call.
                let _owed = erase_log(conn);
                Ok((c, body))
            })
            .await;
        match written {
            Ok((c, body)) => {
                if previous.moved {
                    self.memory.forget_connection(&c.id);
                } else if !is_new {
                    // What was handed over for one attempt was handed over for the record as it was.
                    self.memory.drop_provided(&c.id);
                }
                self.apply(&c.id, plans, &epoch).await;
                #[cfg(test)]
                self.maybe_hold_before_pool_close(&c.id).await;
                if !is_new {
                    self.sessions.close_conn(&c.id);
                    self.running_tests.cancel_conn(&c.id);
                    self.catalog.invalidate(&c.id, "", "", true);
                    self.pools.close_conn(&c.id).await;
                }
                Ok(Self::with_secrets(&self.memory, c, &body))
            }
            Err(e) => {
                self.discard(&plans).await;
                Err(e)
            }
        }
    }

    /// Parts a connection from the secrets of the endpoint it is leaving, before anything of the
    /// new one is stored: the record first, so that a failure leaves no password rather than one
    /// beside the wrong endpoint.
    async fn detach(&self, c: &Connection, references: [String; 2], epoch: &Snapshot) -> Result<(), Error> {
        if references.iter().all(String::is_empty) {
            return Ok(());
        }
        let (vault, row, body) = (self.parts.vault.clone(), c.clone(), Body::of(c, String::new(), String::new()));
        let (epoch, ssh) = (epoch.clone(), self.parts.ssh.clone());
        self.db(move |conn| {
            let tx = conn.transaction().map_err(|e| db_error("begin part database connection", e))?;
            check_ssh(ssh.as_deref(), &tx, &row)?;
            records::update(&tx, &vault, &row, &body)?;
            commit_under(tx, &vault, &epoch, "commit part database connection")?;
            // The sealed references this overwrote leave the log too, now or at a later call.
            let _owed = erase_log(conn);
            Ok(())
        })
        .await?;
        self.memory.forget_connection(&c.id);
        self.sessions.close_conn(&c.id);
        self.running_tests.cancel_conn(&c.id);
        self.catalog.invalidate(&c.id, "", "", true);
        self.pools.close_conn(&c.id).await;
        for reference in &references {
            self.delete_secret(reference).await;
        }
        Ok(())
    }

    /// Every check of a save that reads the database: the id and times, the name, and what the
    /// record named before.
    async fn prepare(&self, mut c: Connection) -> Result<(Connection, Previous), Error> {
        let (vault, ids, clock) = (self.parts.vault.clone(), Arc::clone(&self.parts.ids), Arc::clone(&self.parts.clock));
        let ssh = self.parts.ssh.clone();
        self.db(move |conn| {
            let tx = conn.transaction().map_err(|e| db_error("begin save database connection", e))?;
            check_ssh(ssh.as_deref(), &tx, &c)?;
            let mut previous = Previous::default();
            if c.id.is_empty() {
                prepare_new(&tx, ids.as_ref(), clock.as_ref(), &mut c)?;
            } else {
                let row = records::load_visible(&tx, &c.id, &c.scope.workspace_id)?;
                if row.scope()? != c.scope {
                    return Err(invalid("the scope of a connection cannot change"));
                }
                let (old, body) = row.open(&vault)?;
                c.created_at = old.created_at;
                c.updated_at = now(clock.as_ref());
                previous = Previous { references: [body.password_ref, body.key_password_ref], moved: !same_endpoint(&c, &old) };
            }
            if records::name_taken(&tx, &c.scope, &c.settings.name, &c.id)? {
                return Err(name_taken());
            }
            Ok((c, previous))
        })
        .await
    }

    async fn put_secrets(&self, c: &Connection, plans: &mut [Plan; 2]) -> Result<(), Error> {
        // Nothing the record names is written over: it must still be there when the save fails.
        let replaces = plans.iter().any(|p| !p.put.is_empty() && !p.previous.is_empty());
        let stored = if replaces { self.parts.secrets.list_owned(Owner::Database).await? } else { Vec::new() };
        for p in plans.iter_mut().filter(|p| !p.put.is_empty()) {
            let scope = SecretScope { kind: c.scope.kind.as_str().to_owned(), id: c.scope.workspace_id.clone() };
            let [first, second] = p.slot.secret_names(&c.id);
            let named = stored.iter().any(|secret| secret.secret_id == p.previous && secret.name == first);
            let name = if named { second } else { first };
            let put = self.parts.secrets.put_owned(Owner::Database, scope, &name, SECRET_NOTE, p.put.clone()).await;
            // Only the code: the cause is another module's text and must not travel next to a
            // secret.
            p.reference = put.map_err(|e| Error::new(e.code(), "store database secret failed"))?.secret_id;
            self.parts.host.secrets_changed().await;
        }
        Ok(())
    }

    async fn apply(&self, id: &str, plans: [Plan; 2], epoch: &Snapshot) {
        let held: Vec<Value> = plans.iter().filter(|p| !p.keep.is_empty()).map(|p| p.keep.clone()).collect();
        if !held.is_empty() {
            self.parts.host.secrets_held(held).await;
        }
        for p in plans {
            if p.forget {
                self.memory.forget(id, p.slot);
            }
            // The one the record named before this save wrote another.
            if !p.put.is_empty() && p.reference != p.previous {
                self.delete_secret(&p.previous).await;
            }
            if !p.keep.is_empty() {
                // After a lock nothing is kept; the record is written, so the save still answers.
                let _ = self.parts.vault.with_unlocked(epoch, || {
                    self.memory.keep(id, p.slot, p.keep);
                    Ok(())
                });
            }
            self.delete_secret(&p.delete).await;
        }
    }

    /// Removes the secrets written for a save that did not commit; what the record names was not
    /// written over. A locked vault deletes nothing: the sweep of the next unlock does.
    async fn discard(&self, plans: &[Plan; 2]) {
        for p in plans.iter().filter(|p| !p.put.is_empty() && p.reference != p.previous) {
            self.delete_secret(&p.reference).await;
        }
    }

    pub(crate) async fn delete_secret(&self, reference: &str) {
        if reference.is_empty() {
            return;
        }
        match self.parts.secrets.delete_owned(Owner::Database, reference).await {
            Ok(()) => self.parts.host.secrets_changed().await,
            Err(e) if e.code() == Code::StoreRecordNotFound => {}
            Err(e) => self.parts.host.warn("delete database secret", e.code()),
        }
    }
}

#[cfg(test)]
pub(crate) type HoldPair = (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>);

#[cfg(test)]
pub(crate) type SaveHoldMap = std::sync::Mutex<std::collections::HashMap<String, HoldPair>>;

#[cfg(test)]
impl Database {
    pub(crate) fn hold_save_before_pool_close(&self, conn_id: &str) -> HoldPair {
        let pair = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
        let mut map = self.save_pool_close_holds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        map.insert(conn_id.to_owned(), (Arc::clone(&pair.0), Arc::clone(&pair.1)));
        pair
    }

    async fn maybe_hold_before_pool_close(&self, conn_id: &str) {
        let pair = self.save_pool_close_holds.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(conn_id);
        if let Some((entered, release)) = pair {
            entered.notify_one();
            release.notified().await;
        }
    }
}
