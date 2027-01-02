//! Single-actor connection pool manager (one pool per connection, max 4 live connections per pool).
//!
//! All pool entries live inside the actor task. The vault lock guard only increments `lock_gen`,
//! cancels the current epoch token, clears `held_passwords`, and sends a non-blocking `Lock`
//! message — zero I/O, zero async waits.

mod actor;
mod handle;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use zeroize::Zeroizing;

use actor::{Actor, ActorMsg};
#[cfg(test)]
pub(crate) use handle::MAX_POOL_CONNS;
pub(crate) use handle::{CheckedOut, DedicatedSpec, PoolHandle};

use crate::memory::Slot;
use crate::model::Connection;
use crate::save::same_endpoint;
use crate::service::Database;

/// How long an unleased pool remains open before closing (DB-10, DB-E28).
pub const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Poll interval for the idle deadline so an injected `FakeClock` can trigger expiry.
const IDLE_POLL: Duration = Duration::from_secs(10);

struct PoolsSync {
    closed: bool,
    epoch_cancel: CancellationToken,
    tx: Option<mpsc::UnboundedSender<ActorMsg>>,
    held_secrets: HashMap<(String, u64, Slot), Secret<Vec<u8>>>,
    live_handles: HashMap<String, (u64, Weak<PoolHandle>)>,
}

/// Manages all per-connection pools for a [`Database`].
pub(crate) struct Pools {
    lock_gen: AtomicU64,
    root_cancel: CancellationToken,
    pub(super) tasks: TaskTracker,
    sync: Mutex<PoolsSync>,
}

/// A hold on a connection's pool. While any lease exists, the pool never closes for idle (DB-E28).
/// Dropping a `Lease` releases it back to the actor automatically.
pub struct Lease {
    conn_id: String,
    gen: u64,
    handle: Arc<PoolHandle>,
    tx: mpsc::UnboundedSender<ActorMsg>,
    released: bool,
}

impl Lease {
    pub(crate) fn gen(&self) -> u64 {
        self.gen
    }

    pub(crate) fn handle(&self) -> Arc<PoolHandle> {
        Arc::clone(&self.handle)
    }

    pub(crate) async fn cancelled(&self) {
        self.handle.cancelled().await;
    }

    pub(crate) fn closed_err(&self) -> Error {
        self.handle.closed_err()
    }

    #[cfg(test)]
    pub(crate) fn has_password(&self) -> bool {
        self.handle.has_password()
    }

    /// Releases the lease immediately (dropping it does the same).
    pub fn release(mut self) {
        if !self.released {
            self.released = true;
            let _ = self.tx.send(ActorMsg::Release { conn_id: self.conn_id.clone(), gen: self.gen });
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if !self.released {
            self.released = true;
            let _ = self.tx.send(ActorMsg::Release { conn_id: std::mem::take(&mut self.conn_id), gen: self.gen });
        }
    }
}

impl Pools {
    pub(crate) fn new() -> Arc<Self> {
        let root_cancel = CancellationToken::new();
        let epoch_cancel = root_cancel.child_token();
        Arc::new(Self {
            lock_gen: AtomicU64::new(0),
            root_cancel,
            tasks: TaskTracker::new(),
            sync: Mutex::new(PoolsSync {
                closed: false,
                epoch_cancel,
                tx: None,
                held_secrets: HashMap::new(),
                live_handles: HashMap::new(),
            }),
        })
    }

    pub(crate) fn lock_gen(&self) -> u64 {
        self.lock_gen.load(Ordering::Acquire)
    }

    pub(crate) fn epoch_cancel(&self) -> CancellationToken {
        self.sync.lock().unwrap_or_else(PoisonError::into_inner).epoch_cancel.clone()
    }

    /// Called synchronously from the vault lock guard. Performs ZERO I/O and never blocks.
    pub(crate) fn on_vault_lock(&self) {
        let next_gen = self.lock_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        sync.epoch_cancel.cancel();
        sync.epoch_cancel = self.root_cancel.child_token();
        sync.held_secrets.clear();
        sync.live_handles.clear();
        if let Some(tx) = &sync.tx {
            let _ = tx.send(ActorMsg::Lock { lock_gen: next_gen });
        }
    }

    pub(crate) fn register_secret(&self, conn_id: &str, gen: u64, slot: Slot, secret: &[u8]) {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        if !sync.closed && !secret.is_empty() {
            sync.held_secrets.insert((conn_id.to_owned(), gen, slot), Secret::new(secret.to_vec()));
        }
    }

    pub(crate) fn unregister_secrets(&self, conn_id: &str, gen: u64) {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        sync.held_secrets.remove(&(conn_id.to_owned(), gen, Slot::Password));
        sync.held_secrets.remove(&(conn_id.to_owned(), gen, Slot::KeyPassword));
    }

    pub(crate) fn held_secrets(&self, limit: usize) -> Vec<Secret<Vec<u8>>> {
        self.sync.lock().unwrap_or_else(PoisonError::into_inner).held_secrets.values().take(limit).cloned().collect()
    }

    pub(crate) fn register_live_handle(&self, conn_id: &str, handle: &Arc<PoolHandle>) {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        if !sync.closed && !handle.is_cancelled() {
            sync.live_handles.insert(conn_id.to_owned(), (handle.gen(), Arc::downgrade(handle)));
        }
    }

    pub(crate) fn unregister_live_handle(&self, conn_id: &str, gen: u64) {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        if sync.live_handles.get(conn_id).is_some_and(|(g, _)| *g == gen) {
            sync.live_handles.remove(conn_id);
        }
    }

    /// Returns the secret held by a live pool whose record matches `c`'s endpoint.
    pub(crate) fn open_secret(&self, c: &Connection, slot: Slot) -> Option<Zeroizing<Vec<u8>>> {
        let weak = {
            let sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            if sync.closed {
                return None;
            }
            sync.live_handles.get(&c.id).map(|(_, w)| Weak::clone(w))?
        };
        let handle = weak.upgrade()?;
        if handle.is_cancelled() || !same_endpoint(handle.conn(), c) || !same_endpoint(c, handle.conn()) {
            return None;
        }
        let secrets = handle.secrets().ok()?;
        let val = match slot {
            Slot::Password => secrets.password,
            Slot::KeyPassword => secrets.key_password,
        };
        (!val.is_empty()).then_some(val)
    }

    /// Closes any open or opening pool for `conn_id` and waits until it has been removed.
    pub(crate) async fn close_conn(&self, conn_id: &str) {
        let tx = self.sync.lock().unwrap_or_else(PoisonError::into_inner).tx.clone();
        let Some(tx) = tx else { return };
        let (ack, done) = oneshot::channel();
        if tx.send(ActorMsg::CloseConn { conn_id: conn_id.to_owned(), ack }).is_ok() {
            let _ = done.await;
        }
    }

    /// Stops the pool actor, closes every pool and waits for all pool tasks to finish.
    pub(crate) async fn stop(&self) {
        let tx = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            sync.closed = true;
            sync.epoch_cancel.cancel();
            sync.held_secrets.clear();
            sync.live_handles.clear();
            sync.tx.take()
        };
        self.root_cancel.cancel();
        if let Some(tx) = tx {
            let _ = tx.send(ActorMsg::Stop);
        }
        self.tasks.close();
        self.tasks.wait().await;
    }

    /// Synchronous stop and cancellation for `Drop for Database`.
    pub(crate) fn abort(&self) {
        let tx = {
            let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
            sync.closed = true;
            sync.epoch_cancel.cancel();
            sync.held_secrets.clear();
            sync.live_handles.clear();
            sync.tx.take()
        };
        self.root_cancel.cancel();
        if let Some(tx) = tx {
            let _ = tx.send(ActorMsg::Stop);
        }
    }

    fn ensure_actor(self: &Arc<Self>, db: &Arc<Database>) -> Result<(mpsc::UnboundedSender<ActorMsg>, CancellationToken, u64), Error> {
        let mut sync = self.sync.lock().unwrap_or_else(PoisonError::into_inner);
        if sync.closed {
            return Err(Error::new(Code::Unavailable, "the database service is closed"));
        }
        let lock_gen = self.lock_gen.load(Ordering::Acquire);
        let epoch_cancel = sync.epoch_cancel.clone();
        if let Some(tx) = &sync.tx {
            if !tx.is_closed() {
                return Ok((tx.clone(), epoch_cancel, lock_gen));
            }
        }
        let (tx, rx) = mpsc::unbounded_channel();
        sync.tx = Some(tx.clone());
        let actor = Actor::new(Arc::downgrade(db), Arc::downgrade(self), tx.downgrade());
        self.tasks.spawn(actor.run(rx));
        Ok((tx, epoch_cancel, lock_gen))
    }
}

impl Database {
    /// Acquires a lease on the connection's pool, opening it on first use.
    /// Rule 1: every call checks that the vault is unlocked and that `workspace_id` sees the record.
    pub async fn acquire(self: &Arc<Self>, id: &str, workspace_id: &str) -> Result<Lease, Error> {
        let epoch = self.require_unlocked()?;
        self.load(id, workspace_id).await?;
        let (tx, epoch_cancel, lock_gen) = self.pools.ensure_actor(self)?;
        let (reply, wait) = oneshot::channel();
        let msg = ActorMsg::Acquire { conn_id: id.to_owned(), workspace_id: workspace_id.to_owned(), epoch, lock_gen, epoch_cancel, reply };
        if tx.send(msg).is_err() {
            return Err(Error::new(Code::Unavailable, "the database service is closed"));
        }
        wait.await.map_err(|_| Error::new(Code::Unavailable, "the database service is closed"))?
    }
}
