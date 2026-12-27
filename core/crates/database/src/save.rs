//! Save, delete and duplicate: Go's `save.go` and `duplicate.go`, in their order. The secret store
//! opens transactions of its own, so secrets are written before the record and removed after it.

use std::future::Future;
use std::sync::Arc;
use std::time::SystemTime;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::redact::Secret;
use fugue_secretstore::{Owner, Scope as SecretScope};
use fugue_storage::db_error;
use fugue_storage::rusqlite::Connection as Sqlite;
use fugue_vault::{Snapshot, State};

use crate::memory::Slot;
use crate::model::{Auth, Connection, SaveInput, SaveMode, ScopeKind, MAX_CONNECTIONS, MAX_NAME_CHARS, MAX_SECRET_BYTES};
use crate::records::{self, Body};
use crate::service::{locked, Database};
use crate::time::{from_millis, millis};
use crate::validate::{invalid, normalize, validate_name};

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
    if secret.reveal().len() > MAX_SECRET_BYTES {
        return Err(invalid("a secret must be at most 4096 bytes"));
    }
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

fn name_taken() -> Error {
    Error::new(Code::DatabaseNameTaken, "another connection in this scope already uses this name")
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
fn prepare_new(conn: &Sqlite, ids: &dyn IdGenerator, clock: &dyn Clock, c: &mut Connection) -> Result<(), Error> {
    if records::count_in_scope(conn, &c.scope)? >= MAX_CONNECTIONS {
        return Err(invalid("the scope already holds the maximum number of connections"));
    }
    c.id = ids.new_id().map_err(|e| Error::wrap(Code::Internal, "generate database connection id", e))?;
    c.created_at = now(clock);
    c.updated_at = c.created_at;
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
        let SaveInput { draft, mut secrets, clear_password, clear_key_password, pending_id } = input;
        let c = normalize(&draft)?;
        let epoch = self.require_unlocked()?;
        if secrets.password.is_empty() && !clear_password && !pending_id.is_empty() {
            // One save gets the password of a parsed URL, whatever comes of it.
            if let Some(password) = self.memory.take_pending(&pending_id, &c, self.parts.clock.now())? {
                secrets.password = password;
            }
        }
        self.save_checked(c, secrets.password, secrets.key_password, [clear_password, clear_key_password], epoch).await
    }

    /// A connection may name a configuration its scope sees, and a global one only a global one.
    async fn check_ssh(&self, c: &Connection) -> Result<(), Error> {
        let id = &c.settings.ssh_config_id;
        if id.is_empty() {
            return Ok(());
        }
        let Some(ssh) = &self.parts.ssh else { return Err(invalid("ssh configurations are unavailable")) };
        let scope = match ssh.scope(id, &c.scope.workspace_id).await {
            Ok(scope) => scope,
            Err(e) if e.code() == Code::SSHNotFound => return Err(invalid("the ssh configuration does not exist in this scope")),
            Err(e) => return Err(Error::new(e.code(), "check ssh configuration failed")),
        };
        if c.scope.kind == ScopeKind::Global && scope.kind != ScopeKind::Global {
            return Err(invalid("a global connection may use only a global ssh configuration"));
        }
        Ok(())
    }

    async fn save_checked(
        &self,
        c: Connection,
        password: Value,
        key_password: Value,
        clear: [bool; 2],
        epoch: Snapshot,
    ) -> Result<Connection, Error> {
        let _one = self.writes.lock().await;
        self.check_ssh(&c).await?;
        let is_new = c.id.is_empty();
        let (c, previous) = self.prepare(c).await?;
        let no_auth = c.auth == Auth::None;
        // Every check of the request comes before anything changes. A connection that moves keeps
        // none of its secrets.
        let [previous_password, previous_key] = if previous.moved { Default::default() } else { previous.references.clone() };
        let mut plans = [
            plan(Slot::Password, c.save_mode, password, clear[0], no_auth, previous_password)?,
            plan(Slot::KeyPassword, c.save_mode, key_password, clear[1], no_auth || c.settings.ssl_key_path.is_empty(), previous_key)?,
        ];
        if !is_new {
            // What was handed over for one attempt was handed over for the record as it was.
            self.memory.drop_provided(&c.id);
        }
        if previous.moved {
            self.detach(&c, previous.references).await?;
        }
        if let Err(error) = self.put_secrets(&c, &mut plans).await {
            self.discard(&plans).await;
            return Err(error);
        }
        let body = Body::of(&c, plans[0].reference.clone(), plans[1].reference.clone());
        let vault = self.parts.vault.clone();
        let written = self
            .db(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin write database connection", e))?;
                if is_new {
                    records::insert(&tx, &vault, &c, &body)?;
                } else {
                    records::update(&tx, &vault, &c, &body)?;
                }
                tx.commit().map_err(|e| db_error("commit save database connection", e))?;
                Ok((c, body))
            })
            .await;
        match written {
            Ok((c, body)) => {
                self.apply(&c.id, plans, &epoch).await;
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
    async fn detach(&self, c: &Connection, references: [String; 2]) -> Result<(), Error> {
        self.memory.forget_connection(&c.id);
        if references.iter().all(String::is_empty) {
            return Ok(());
        }
        let (vault, row, body) = (self.parts.vault.clone(), c.clone(), Body::of(c, String::new(), String::new()));
        self.db(move |conn| records::update(conn, &vault, &row, &body)).await?;
        for reference in &references {
            self.delete_secret(reference).await;
        }
        Ok(())
    }

    /// Every check of a save that reads the database: the id and times, the name, and what the
    /// record named before.
    async fn prepare(&self, mut c: Connection) -> Result<(Connection, Previous), Error> {
        let (vault, ids, clock) = (self.parts.vault.clone(), Arc::clone(&self.parts.ids), Arc::clone(&self.parts.clock));
        self.db(move |conn| {
            let tx = conn.transaction().map_err(|e| db_error("begin save database connection", e))?;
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

    /// Removes a connection, its history and its secrets.
    pub async fn delete(self: &Arc<Self>, id: String, workspace_id: String) -> Result<(), Error> {
        let this = Arc::clone(self);
        self.write(async move {
            this.require_unlocked()?;
            let _one = this.writes.lock().await;
            let (vault, row, workspace) = (this.parts.vault.clone(), id.clone(), workspace_id.clone());
            // `None` when the record does not open: it is damaged.
            let body = this
                .db(move |conn| match records::load_visible(conn, &row, &workspace)?.open(&vault) {
                    Ok((_, body)) => Ok(Some(body)),
                    Err(_) if vault.snapshot().state == State::Unlocked => Ok(None),
                    Err(_) => Err(locked()),
                })
                .await?;
            let row = id.clone();
            this.db(move |conn| {
                let deleted = conn.execute("DELETE FROM database_connections WHERE connection_id = ?1", [row]);
                deleted.map(drop).map_err(|e| db_error("delete database connection", e))
            })
            .await?;
            this.memory.forget_connection(&id);
            match body {
                Some(body) => {
                    this.delete_secret(&body.password_ref).await;
                    this.delete_secret(&body.key_password_ref).await;
                    Ok(())
                }
                // What it named cannot be read: the secrets no connection names go.
                None => this.sweep().await,
            }
        })
        .await
    }

    /// Copies a connection under a new id, without its password and key password: neither
    /// follows a copy. An empty name gives a free `<name> (copy)`.
    pub async fn duplicate(self: &Arc<Self>, id: String, workspace_id: String, name: String) -> Result<Connection, Error> {
        let this = Arc::clone(self);
        self.write(async move {
            this.require_unlocked()?;
            if !name.is_empty() {
                validate_name(&name)?;
            }
            let _one = this.writes.lock().await;
            let db = Arc::clone(&this);
            this.db(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin duplicate database connection", e))?;
                let (mut c, _) = records::load_visible(&tx, &id, &workspace_id)?.open(&db.parts.vault)?;
                c.settings.name = copy_name(&tx, &c, &name)?;
                prepare_new(&tx, db.parts.ids.as_ref(), db.parts.clock.as_ref(), &mut c)?;
                records::insert(&tx, &db.parts.vault, &c, &Body::of(&c, String::new(), String::new()))?;
                tx.commit().map_err(|e| db_error("commit duplicate database connection", e))?;
                Ok(c)
            })
            .await
        })
        .await
    }
}

/// The requested name, or the first free `<name> (copy)`, `<name> (copy 2)` and so on, cut to fit
/// the name limit.
fn copy_name(conn: &Sqlite, source: &Connection, requested: &str) -> Result<String, Error> {
    if !requested.is_empty() {
        if records::name_taken(conn, &source.scope, requested, "")? {
            return Err(name_taken());
        }
        return Ok(requested.to_owned());
    }
    for n in 1..=MAX_CONNECTIONS + 1 {
        let suffix = if n == 1 { " (copy)".to_owned() } else { format!(" (copy {n})") };
        let stem: String = source.settings.name.chars().take(MAX_NAME_CHARS - suffix.len()).collect();
        let candidate = stem + &suffix;
        if !records::name_taken(conn, &source.scope, &candidate, "")? {
            return Ok(candidate);
        }
    }
    Err(Error::new(Code::DatabaseNameTaken, "no free copy name"))
}
