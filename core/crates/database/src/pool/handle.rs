//! Per-connection pool handle (`MAX_POOL_CONNS = 4`), connection checkout/return guard, and
//! `open_pool` with secret binding, SSH scope isolation, and post-connect record re-check.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_vault::{Snapshot, Vault};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::connect::{connect_message, connect_once, DbConn, FORWARD_ATTEMPTS};
use crate::memory::Slot;
use crate::model::{Auth, Connection};
use crate::pool::Pools;
use crate::ports::SshConfigs;
use crate::save::same_endpoint;
use crate::service::{locked, Database};
use crate::testconn::CONNECT_TIMEOUT;

/// Maximum live connections owned by a single pool.
pub const MAX_POOL_CONNS: usize = 4;

/// Immutable inputs captured when a pool opens; password is zeroized when the pool handle drops.
struct PoolSpec {
    conn: Connection,
    password: Zeroizing<Vec<u8>>,
    ssh: Option<Arc<dyn SshConfigs>>,
    home: PathBuf,
}

/// Live pool for a single connection record.
pub(crate) struct PoolHandle {
    spec: PoolSpec,
    vault: Vault,
    epoch: Snapshot,
    pools: Arc<Pools>,
    conn_id: String,
    gen: u64,
    cancel: CancellationToken,
    sem: Arc<Semaphore>,
    idle: Mutex<Vec<DbConn>>,
}

impl PoolHandle {
    pub(crate) fn password(&self) -> &[u8] {
        &self.spec.password
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub(crate) async fn cancelled(&self) {
        self.cancel.cancelled().await;
    }

    /// Cancels all waiters/checkouts and drops every idle connection (releasing their tunnels).
    pub(crate) fn close(&self) {
        self.cancel.cancel();
        let drained: Vec<DbConn> = self.idle.lock().unwrap_or_else(PoisonError::into_inner).drain(..).collect();
        drop(drained);
        self.pools.unregister_password(&self.conn_id, self.gen);
    }

    /// Checks out a connection, waiting at most `CONNECT_TIMEOUT` for one of the 4 slots.
    /// When `force_fresh` is false, reuses an idle connection if available.
    pub(crate) async fn checkout(self: &Arc<Self>, force_fresh: bool) -> Result<CheckedOut, Error> {
        if self.cancel.is_cancelled() {
            return Err(closed_err(&self.vault, &self.epoch));
        }
        self.vault.with_unlocked(&self.epoch, || Ok(())).map_err(|_| locked())?;

        let permit = tokio::select! {
            res = tokio::time::timeout(CONNECT_TIMEOUT, Arc::clone(&self.sem).acquire_owned()) => {
                match res {
                    Ok(Ok(permit)) => permit,
                    Ok(Err(_)) => return Err(closed_err(&self.vault, &self.epoch)),
                    Err(_) => return Err(Error::new(Code::DatabaseTimeout, connect_message(Code::DatabaseTimeout))),
                }
            }
            () = self.cancel.cancelled() => return Err(closed_err(&self.vault, &self.epoch)),
        };

        if !force_fresh {
            if let Some(conn) = self.idle.lock().unwrap_or_else(PoisonError::into_inner).pop() {
                if self.cancel.is_cancelled() || self.vault.with_unlocked(&self.epoch, || Ok(())).is_err() {
                    drop(conn);
                    return Err(closed_err(&self.vault, &self.epoch));
                }
                return Ok(CheckedOut { pool: Arc::clone(self), conn: Some(conn), _permit: permit, reused: true });
            }
        }

        let mut sink = |_| {};
        let dial = connect_once(
            self.spec.ssh.as_deref(),
            &self.spec.conn,
            // Rule 5: always forward in the connection's own scope, never the caller's.
            &self.spec.conn.scope.workspace_id,
            &self.spec.password,
            &self.spec.home,
            FORWARD_ATTEMPTS,
            &mut sink,
        );
        let conn = tokio::select! {
            res = dial => res.map_err(|fail| Error::new(fail.code, connect_message(fail.code)))?,
            () = self.cancel.cancelled() => return Err(closed_err(&self.vault, &self.epoch)),
        };

        if self.cancel.is_cancelled() || self.vault.with_unlocked(&self.epoch, || Ok(())).is_err() {
            drop(conn);
            return Err(closed_err(&self.vault, &self.epoch));
        }
        Ok(CheckedOut { pool: Arc::clone(self), conn: Some(conn), _permit: permit, reused: false })
    }
}

impl Drop for PoolHandle {
    fn drop(&mut self) {
        self.pools.unregister_password(&self.conn_id, self.gen);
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
    /// vault has not locked since it opened.
    pub(crate) fn return_to_pool(mut self) {
        let Some(conn) = self.conn.take() else { return };
        if self.pool.cancel.is_cancelled() || self.pool.vault.with_unlocked(&self.pool.epoch, || Ok(())).is_err() {
            drop(conn);
            return;
        }
        self.pool.idle.lock().unwrap_or_else(PoisonError::into_inner).push(conn);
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
    let initial_updated_at = c.updated_at;
    let initial_pw_ref = body.password_ref;

    let password = match db.secret(&c, Slot::Password).await? {
        Some(pw) if !pw.is_empty() => pw,
        _ if c.auth == Auth::UserPassword => {
            return Err(Error::new(Code::DatabasePasswordRequired, connect_message(Code::DatabasePasswordRequired)));
        }
        _ => Zeroizing::new(Vec::new()),
    };

    // Rule 6: keep the password visible to `held_secrets` immediately after `take_provided`
    // removes it from `memory`, until the pool closes or the vault locks.
    if !password.is_empty() {
        db.pools.register_password(&conn_id, gen, &password);
    }

    #[cfg(test)]
    db.run_pool_open_hook().await;

    let res = open_and_verify(&db, c, password, initial_updated_at, &initial_pw_ref, gen, &epoch, lock_gen, &cancel_open).await;
    if res.is_err() {
        db.pools.unregister_password(&conn_id, gen);
    }
    res
}

#[allow(clippy::too_many_arguments)]
async fn open_and_verify(
    db: &Arc<Database>,
    c: Connection,
    password: Zeroizing<Vec<u8>>,
    initial_updated_at: std::time::SystemTime,
    initial_pw_ref: &str,
    gen: u64,
    epoch: &Snapshot,
    lock_gen: u64,
    cancel_open: &CancellationToken,
) -> Result<Arc<PoolHandle>, Error> {
    if cancel_open.is_cancelled() || db.pools.lock_gen() != lock_gen {
        return Err(closed_err(&db.parts.vault, epoch));
    }

    let mut sink = |_| {};
    let dial = connect_once(
        db.parts.ssh.as_deref(),
        &c,
        // Rule 5: forward in the connection's own scope, never the caller's.
        &c.scope.workspace_id,
        &password,
        &db.parts.home,
        FORWARD_ATTEMPTS,
        &mut sink,
    );
    let conn = tokio::select! {
        res = dial => res.map_err(|fail| Error::new(fail.code, connect_message(fail.code)))?,
        () = cancel_open.cancelled() => return Err(closed_err(&db.parts.vault, epoch)),
    };

    // Rule 3: re-check the connection record after connecting so a concurrent Save cannot
    // publish a pool opened against an old record or endpoint.
    let unchanged = {
        let _one = db.writes.lock().await;
        let (stored, stored_body) = db.load(&c.id, &c.scope.workspace_id).await.map_err(|_| changed_err())?;
        stored.updated_at == initial_updated_at
            && same_endpoint(&stored, &c)
            && same_endpoint(&c, &stored)
            && stored.save_mode == c.save_mode
            && stored.settings.database == c.settings.database
            && stored_body.password_ref == initial_pw_ref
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
        spec: PoolSpec { conn: c, password, ssh: db.parts.ssh.clone(), home: db.parts.home.clone() },
        vault: db.parts.vault.clone(),
        epoch: epoch.clone(),
        pools: Arc::clone(&db.pools),
        conn_id,
        gen,
        cancel: handle_cancel,
        sem: Arc::new(Semaphore::new(MAX_POOL_CONNS)),
        idle: Mutex::new(vec![conn]),
    }))
}
