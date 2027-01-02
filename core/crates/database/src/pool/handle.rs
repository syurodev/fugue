//! Per-connection pool handle (`MAX_POOL_CONNS = 4`), connection checkout/return guard, and
//! `open_pool` with secret binding, SSH scope isolation, and post-connect record re-check.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_vault::{Snapshot, Vault};
use rustls::ClientConfig;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::connect::{connect_message, connect_once, connect_once_with_tls, DbConn, OwnedSecrets, FORWARD_ATTEMPTS};
use crate::memory::Slot;
use crate::model::{Auth, Connection};
use crate::pool::Pools;
use crate::ports::SshConfigs;
use crate::save::same_endpoint;
use crate::service::{locked, Database};
use crate::testconn::CONNECT_TIMEOUT;

/// Maximum live connections owned by a single pool.
pub const MAX_POOL_CONNS: usize = 4;

/// Immutable inputs captured so a session can send `CancelRequest` with the same TLS mode
/// and its own `TunnelForward`.
#[derive(Clone)]
pub(crate) struct DedicatedSpec {
    pub(crate) conn: Connection,
    pub(crate) ssh: Option<Arc<dyn SshConfigs>>,
    pub(crate) tls_cfg: Option<Arc<ClientConfig>>,
}

/// Immutable non-secret inputs captured when a pool opens.
struct PoolSpec {
    conn: Connection,
    ssh: Option<Arc<dyn SshConfigs>>,
    home: PathBuf,
    tls_cfg: Option<Arc<ClientConfig>>,
}

/// Live pool for a single connection record.
pub(crate) struct PoolHandle {
    spec: PoolSpec,
    /// Cleared and zeroized immediately by [`PoolHandle::close`], without waiting for leases.
    secrets: Mutex<Option<OwnedSecrets>>,
    current_database: Mutex<Option<String>>,
    vault: Vault,
    epoch: Snapshot,
    pools: Arc<Pools>,
    conn_id: String,
    gen: u64,
    cancel: CancellationToken,
    sem: Arc<Semaphore>,
    /// Idle connections paired with whether they have already served a command (`reused`).
    idle: Mutex<Vec<(DbConn, bool)>>,
}

impl PoolHandle {
    pub(crate) fn gen(&self) -> u64 {
        self.gen
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.spec.conn
    }

    pub(crate) fn current_database(&self) -> Option<String> {
        self.current_database.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn set_current_database(&self, name: String) {
        *self.current_database.lock().unwrap_or_else(PoisonError::into_inner) = Some(name);
    }

    pub(crate) fn cancel_spec(&self) -> DedicatedSpec {
        DedicatedSpec { conn: self.spec.conn.clone(), ssh: self.spec.ssh.clone(), tls_cfg: self.spec.tls_cfg.clone() }
    }

    /// Returns a copy of the pool secrets, or the close/lock error if the pool has been closed.
    pub(crate) fn secrets(&self) -> Result<OwnedSecrets, Error> {
        if self.cancel.is_cancelled() {
            return Err(self.closed_err());
        }
        self.secrets.lock().unwrap_or_else(PoisonError::into_inner).clone().ok_or_else(|| self.closed_err())
    }

    pub(crate) fn password(&self) -> Result<Zeroizing<Vec<u8>>, Error> {
        self.secrets().map(|s| s.password)
    }

    #[cfg(test)]
    pub(crate) fn has_password(&self) -> bool {
        self.secrets.lock().unwrap_or_else(PoisonError::into_inner).is_some()
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub(crate) async fn cancelled(&self) {
        self.cancel.cancelled().await;
    }

    pub(crate) fn closed_err(&self) -> Error {
        closed_err(&self.vault, &self.epoch)
    }

    /// Cancels all waiters/checkouts, zeroizes the password immediately, and drops every idle
    /// connection (releasing their tunnels).
    pub(crate) fn close(&self) {
        self.cancel.cancel();
        let _ = self.secrets.lock().unwrap_or_else(PoisonError::into_inner).take();
        let drained: Vec<(DbConn, bool)> = self.idle.lock().unwrap_or_else(PoisonError::into_inner).drain(..).collect();
        drop(drained);
        self.pools.unregister_live_handle(&self.conn_id, self.gen);
        self.pools.unregister_secrets(&self.conn_id, self.gen);
    }

    /// Checks out a connection, waiting at most `CONNECT_TIMEOUT` for one of the 4 slots.
    /// When `force_fresh` is false, reuses an idle connection if available.
    /// When `force_fresh` is true, drops idle connections before dialing so live sockets stay <= 4.
    pub(crate) async fn checkout(self: &Arc<Self>, force_fresh: bool) -> Result<CheckedOut, Error> {
        if self.cancel.is_cancelled() {
            return Err(self.closed_err());
        }
        self.vault.with_unlocked(&self.epoch, || Ok(())).map_err(|_| locked())?;
        let secrets = self.secrets()?;

        let permit = tokio::select! {
            res = tokio::time::timeout(CONNECT_TIMEOUT, Arc::clone(&self.sem).acquire_owned()) => {
                match res {
                    Ok(Ok(permit)) => permit,
                    Ok(Err(_)) => return Err(self.closed_err()),
                    Err(_) => return Err(Error::new(Code::DatabaseTimeout, connect_message(Code::DatabaseTimeout))),
                }
            }
            () = self.cancel.cancelled() => return Err(self.closed_err()),
        };

        if force_fresh {
            let drained: Vec<(DbConn, bool)> = self.idle.lock().unwrap_or_else(PoisonError::into_inner).drain(..).collect();
            drop(drained);
        } else if let Some((conn, reused)) = self.idle.lock().unwrap_or_else(PoisonError::into_inner).pop() {
            if self.cancel.is_cancelled() || self.vault.with_unlocked(&self.epoch, || Ok(())).is_err() {
                drop(conn);
                return Err(self.closed_err());
            }
            return Ok(CheckedOut { pool: Arc::clone(self), conn: Some(conn), _permit: permit, reused });
        }

        let mut sink = |_| {};
        let dial = connect_once(
            self.spec.ssh.as_deref(),
            &self.spec.conn,
            // Rule 5: always forward in the connection's own scope, never the caller's.
            &self.spec.conn.scope.workspace_id,
            secrets.as_conn(),
            &self.spec.home,
            FORWARD_ATTEMPTS,
            &mut sink,
        );
        let conn = tokio::select! {
            res = dial => res.map_err(|fail| Error::new(fail.code, connect_message(fail.code)))?,
            () = self.cancel.cancelled() => return Err(self.closed_err()),
        };

        if self.cancel.is_cancelled() || self.vault.with_unlocked(&self.epoch, || Ok(())).is_err() {
            drop(conn);
            return Err(self.closed_err());
        }
        Ok(CheckedOut { pool: Arc::clone(self), conn: Some(conn), _permit: permit, reused: false })
    }

    /// Opens a dedicated connection outside the pool's 4-connection semaphore, with its own
    /// `TunnelForward`, from the pool's captured record and password.
    pub(crate) async fn open_dedicated(&self, cancel: &CancellationToken) -> Result<(DbConn, DedicatedSpec), Error> {
        if self.cancel.is_cancelled() || cancel.is_cancelled() {
            return Err(self.closed_err());
        }
        self.vault.with_unlocked(&self.epoch, || Ok(())).map_err(|_| locked())?;
        let secrets = self.secrets()?;

        let mut sink = |_| {};
        let dial = connect_once_with_tls(
            self.spec.ssh.as_deref(),
            &self.spec.conn,
            &self.spec.conn.scope.workspace_id,
            secrets.as_conn(),
            &self.spec.home,
            FORWARD_ATTEMPTS,
            &mut sink,
        );
        let (conn, tls_cfg) = tokio::select! {
            res = dial => res.map_err(|fail| Error::new(fail.code, connect_message(fail.code)))?,
            () = self.cancel.cancelled() => return Err(self.closed_err()),
            () = cancel.cancelled() => return Err(Error::new(Code::Unavailable, "the session was closed")),
        };

        if self.cancel.is_cancelled() || cancel.is_cancelled() || self.vault.with_unlocked(&self.epoch, || Ok(())).is_err() {
            drop(conn);
            return Err(self.closed_err());
        }
        let spec = DedicatedSpec { conn: self.spec.conn.clone(), ssh: self.spec.ssh.clone(), tls_cfg };
        Ok((conn, spec))
    }
}

impl Drop for PoolHandle {
    fn drop(&mut self) {
        self.pools.unregister_secrets(&self.conn_id, self.gen);
    }
}

/// A borrowed connection from a [`PoolHandle`].
/// Dropping it without calling [`CheckedOut::return_to_pool`] drops the connection and its tunnel.
pub(crate) struct CheckedOut {
    pool: Arc<PoolHandle>,
    conn: Option<DbConn>,
    _permit: OwnedSemaphorePermit,
    reused: bool,
}

impl CheckedOut {
    pub(crate) fn reused(&self) -> bool {
        self.reused
    }

    pub(crate) fn conn_mut(&mut self) -> Option<&mut DbConn> {
        self.conn.as_mut()
    }

    /// Returns the connection to the pool's idle list only if the pool is still open and the
    /// vault has not locked since it opened. Returned connections are marked `reused = true`.
    pub(crate) fn return_to_pool(mut self) {
        let Some(conn) = self.conn.take() else { return };
        if self.pool.cancel.is_cancelled() || self.pool.vault.with_unlocked(&self.pool.epoch, || Ok(())).is_err() {
            drop(conn);
            return;
        }
        self.pool.idle.lock().unwrap_or_else(PoisonError::into_inner).push((conn, true));
    }
}

fn closed_err(vault: &Vault, epoch: &Snapshot) -> Error {
    if vault.with_unlocked(epoch, || Ok(())).is_err() {
        locked()
    } else {
        Error::new(Code::Unavailable, "the database connection was closed")
    }
}

fn changed_err() -> Error {
    Error::new(Code::FailedPrecondition, "the database connection changed")
}

/// Opens a new pool for `conn_id` as visible to `workspace_id`.
/// Enforces secret binding (Rule 3), `held_secrets` continuity (Rule 6), connection-scope SSH
/// forwarding (Rule 5), and post-connect record verification (Rule 3).
pub(crate) async fn open_pool(
    db: Arc<Database>,
    conn_id: String,
    workspace_id: String,
    gen: u64,
    epoch: Snapshot,
    lock_gen: u64,
    cancel_open: CancellationToken,
) -> Result<Arc<PoolHandle>, Error> {
    db.parts.vault.with_unlocked(&epoch, || Ok(())).map_err(|_| locked())?;
    if cancel_open.is_cancelled() {
        return Err(closed_err(&db.parts.vault, &epoch));
    }

    let (c, body) = db.load(&conn_id, &workspace_id).await?;
    let initial = OpenRecord { updated_at: c.updated_at, pw_ref: body.password_ref, key_pw_ref: body.key_password_ref };

    let password = match db.secret(&c, Slot::Password).await? {
        Some(pw) if !pw.is_empty() => pw,
        _ if c.auth == Auth::UserPassword => {
            return Err(Error::new(Code::DatabasePasswordRequired, connect_message(Code::DatabasePasswordRequired)));
        }
        _ => Zeroizing::new(Vec::new()),
    };
    let key_password = if c.settings.ssl_key_path.is_empty() {
        Zeroizing::new(Vec::new())
    } else {
        db.secret(&c, Slot::KeyPassword).await?.unwrap_or_else(|| Zeroizing::new(Vec::new()))
    };
    let secrets = OwnedSecrets { password, key_password };

    // Rule 6: keep secrets visible to `held_secrets` immediately after `take_provided`
    // removes them from `memory`, until the pool closes or the vault locks.
    db.pools.register_secret(&conn_id, gen, Slot::Password, &secrets.password);
    db.pools.register_secret(&conn_id, gen, Slot::KeyPassword, &secrets.key_password);

    #[cfg(test)]
    db.run_pool_open_hook().await;

    let res = open_and_verify(&db, c, secrets, &initial, gen, &epoch, lock_gen, &cancel_open).await;
    if res.is_err() {
        db.pools.unregister_secrets(&conn_id, gen);
    }
    res
}

struct OpenRecord {
    updated_at: std::time::SystemTime,
    pw_ref: String,
    key_pw_ref: String,
}

#[allow(clippy::too_many_arguments)]
async fn open_and_verify(
    db: &Arc<Database>,
    c: Connection,
    secrets: OwnedSecrets,
    initial: &OpenRecord,
    gen: u64,
    epoch: &Snapshot,
    lock_gen: u64,
    cancel_open: &CancellationToken,
) -> Result<Arc<PoolHandle>, Error> {
    if cancel_open.is_cancelled() || db.pools.lock_gen() != lock_gen {
        return Err(closed_err(&db.parts.vault, epoch));
    }

    let mut sink = |_| {};
    let dial = connect_once_with_tls(
        db.parts.ssh.as_deref(),
        &c,
        // Rule 5: forward in the connection's own scope, never the caller's.
        &c.scope.workspace_id,
        secrets.as_conn(),
        &db.parts.home,
        FORWARD_ATTEMPTS,
        &mut sink,
    );
    let (conn, tls_cfg) = tokio::select! {
        res = dial => res.map_err(|fail| Error::new(fail.code, connect_message(fail.code)))?,
        () = cancel_open.cancelled() => return Err(closed_err(&db.parts.vault, epoch)),
    };

    // Rule 3: re-check the connection record after connecting so a concurrent Save cannot
    // publish a pool opened against an old record or endpoint.
    let unchanged = {
        let _one = db.writes.lock().await;
        let (stored, stored_body) = db.load(&c.id, &c.scope.workspace_id).await.map_err(|_| changed_err())?;
        stored.updated_at == initial.updated_at
            && same_endpoint(&stored, &c)
            && same_endpoint(&c, &stored)
            && stored.save_mode == c.save_mode
            && stored.settings.database == c.settings.database
            && stored_body.password_ref == initial.pw_ref
            && stored_body.key_password_ref == initial.key_pw_ref
    };
    if !unchanged {
        drop(conn);
        return Err(changed_err());
    }

    if cancel_open.is_cancelled() || db.pools.lock_gen() != lock_gen || db.parts.vault.with_unlocked(epoch, || Ok(())).is_err() {
        drop(conn);
        return Err(closed_err(&db.parts.vault, epoch));
    }

    let handle_cancel = cancel_open.child_token();
    let conn_id = c.id.clone();
    Ok(Arc::new(PoolHandle {
        spec: PoolSpec { conn: c, ssh: db.parts.ssh.clone(), home: db.parts.home.clone(), tls_cfg },
        secrets: Mutex::new(Some(secrets)),
        current_database: Mutex::new(None),
        vault: db.parts.vault.clone(),
        epoch: epoch.clone(),
        pools: Arc::clone(&db.pools),
        conn_id,
        gen,
        cancel: handle_cancel,
        sem: Arc::new(Semaphore::new(MAX_POOL_CONNS)),
        // Initial connection just dialed by open_pool is NOT reused.
        idle: Mutex::new(vec![(conn, false)]),
    }))
}
