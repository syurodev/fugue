//! The single actor task that owns every pool entry and handles acquire, finish-open, release,
//! idle expiry, close-connection, lock, and stop messages. Holds only `Weak` references to
//! `Database`, `Pools`, and its own sender so dropping `Database` without `close()` frees it.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::SystemTime;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_vault::Snapshot;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::handle::{self, PoolHandle};
use super::{Lease, Pools, IDLE_POLL, POOL_IDLE_TIMEOUT};
use crate::service::{locked, Database};

pub(super) enum ActorMsg {
    Acquire {
        conn_id: String,
        workspace_id: String,
        epoch: Snapshot,
        lock_gen: u64,
        epoch_cancel: CancellationToken,
        reply: oneshot::Sender<Result<Lease, Error>>,
    },
    FinishOpen {
        conn_id: String,
        gen: u64,
        lock_gen: u64,
        epoch: Snapshot,
        result: Result<Arc<PoolHandle>, Error>,
    },
    Release {
        conn_id: String,
        gen: u64,
    },
    IdleExpired {
        conn_id: String,
        gen: u64,
    },
    CloseConn {
        conn_id: String,
        ack: oneshot::Sender<()>,
    },
    Lock {
        lock_gen: u64,
    },
    Stop,
}

struct PoolEntry {
    gen: u64,
    lock_gen: u64,
    epoch: Snapshot,
    handle: Option<Arc<PoolHandle>>,
    leases: usize,
    waiters: Vec<oneshot::Sender<Result<Lease, Error>>>,
    cancel_open: CancellationToken,
    stop_idle: Option<CancellationToken>,
}

pub(super) struct Actor {
    db: Weak<Database>,
    pools: Weak<Pools>,
    tx: mpsc::WeakUnboundedSender<ActorMsg>,
    entries: HashMap<String, PoolEntry>,
    seq: u64,
}

impl Actor {
    pub(super) fn new(db: Weak<Database>, pools: Weak<Pools>, tx: mpsc::WeakUnboundedSender<ActorMsg>) -> Self {
        Self { db, pools, tx, entries: HashMap::new(), seq: 0 }
    }

    pub(super) async fn run(mut self, mut rx: mpsc::UnboundedReceiver<ActorMsg>) {
        while let Some(msg) = rx.recv().await {
            match msg {
                ActorMsg::Acquire { conn_id, workspace_id, epoch, lock_gen, epoch_cancel, reply } => {
                    self.on_acquire(conn_id, workspace_id, epoch, lock_gen, epoch_cancel, reply);
                }
                ActorMsg::FinishOpen { conn_id, gen, lock_gen, epoch, result } => {
                    self.on_finish_open(&conn_id, gen, lock_gen, &epoch, result);
                }
                ActorMsg::Release { conn_id, gen } => self.on_release(&conn_id, gen),
                ActorMsg::IdleExpired { conn_id, gen } => self.on_idle_expired(&conn_id, gen),
                ActorMsg::CloseConn { conn_id, ack } => {
                    self.close_entry(&conn_id, Error::new(Code::Unavailable, "the database connection was closed"));
                    let _ = ack.send(());
                }
                ActorMsg::Lock { lock_gen } => {
                    let ids: Vec<String> = self.entries.iter().filter(|(_, e)| e.lock_gen < lock_gen).map(|(k, _)| k.clone()).collect();
                    for id in ids {
                        self.close_entry(&id, locked());
                    }
                }
                ActorMsg::Stop => break,
            }
        }
        let ids: Vec<String> = self.entries.keys().cloned().collect();
        for id in ids {
            self.close_entry(&id, Error::new(Code::Unavailable, "the database service is closed"));
        }
    }

    fn on_acquire(
        &mut self,
        conn_id: String,
        workspace_id: String,
        epoch: Snapshot,
        lock_gen: u64,
        epoch_cancel: CancellationToken,
        reply: oneshot::Sender<Result<Lease, Error>>,
    ) {
        let (Some(db), Some(pools), Some(tx)) = (self.db.upgrade(), self.pools.upgrade(), self.tx.upgrade()) else {
            let _ = reply.send(Err(Error::new(Code::Unavailable, "the database service is closed")));
            return;
        };
        let cur_gen = pools.lock_gen();
        if lock_gen != cur_gen || db.parts.vault.with_unlocked(&epoch, || Ok(())).is_err() {
            let _ = reply.send(Err(locked()));
            return;
        }
        // Rule 2: if a lock+unlock happened before this actor ran, evict the stale entry.
        let stale = self.entries.get(&conn_id).is_some_and(|e| {
            e.lock_gen != cur_gen || e.cancel_open.is_cancelled() || db.parts.vault.with_unlocked(&e.epoch, || Ok(())).is_err()
        });
        if stale {
            self.close_entry(&conn_id, locked());
        }
        if let Some(entry) = self.entries.get_mut(&conn_id) {
            if let Some(handle) = entry.handle.as_ref().cloned() {
                Self::grant(entry, &tx, conn_id, handle, reply);
            } else {
                entry.waiters.push(reply);
            }
            return;
        }
        self.seq += 1;
        let gen = self.seq;
        let cancel_open = epoch_cancel.child_token();
        let entry = PoolEntry {
            gen,
            lock_gen: cur_gen,
            epoch: epoch.clone(),
            handle: None,
            leases: 0,
            waiters: vec![reply],
            cancel_open: cancel_open.clone(),
            stop_idle: None,
        };
        self.entries.insert(conn_id.clone(), entry);
        let open_id = conn_id.clone();
        pools.tasks.spawn(async move {
            let result = handle::open_pool(db, open_id.clone(), workspace_id, gen, epoch.clone(), cur_gen, cancel_open).await;
            let _ = tx.send(ActorMsg::FinishOpen { conn_id: open_id, gen, lock_gen: cur_gen, epoch, result });
        });
    }

    fn on_finish_open(&mut self, conn_id: &str, gen: u64, lock_gen: u64, epoch: &Snapshot, result: Result<Arc<PoolHandle>, Error>) {
        let Some(entry) = self.entries.get(conn_id) else {
            if let Ok(h) = result {
                h.close();
            }
            return;
        };
        if entry.gen != gen {
            if let Ok(h) = result {
                h.close();
            }
            return;
        }
        let (Some(db), Some(pools), Some(tx)) = (self.db.upgrade(), self.pools.upgrade(), self.tx.upgrade()) else {
            if let Ok(h) = result {
                h.close();
            }
            self.close_entry(conn_id, Error::new(Code::Unavailable, "the database service is closed"));
            return;
        };
        // Rule 2: never hand out a connection opened under an earlier unlock.
        let unlocked = lock_gen == pools.lock_gen() && db.parts.vault.with_unlocked(epoch, || Ok(())).is_ok();
        let handle = match result {
            Ok(h) if unlocked && !h.is_cancelled() => h,
            Ok(h) => {
                h.close();
                let err = if unlocked { Error::new(Code::Unavailable, "the database connection was closed") } else { locked() };
                self.close_entry(conn_id, err);
                return;
            }
            Err(err) => {
                self.close_entry(conn_id, err);
                return;
            }
        };
        let Some(entry) = self.entries.get_mut(conn_id) else {
            handle.close();
            return;
        };
        entry.handle = Some(Arc::clone(&handle));
        pools.register_live_handle(conn_id, Arc::clone(&handle));
        let waiters = std::mem::take(&mut entry.waiters);
        for w in waiters {
            Self::grant(entry, &tx, conn_id.to_owned(), Arc::clone(&handle), w);
        }
        if entry.leases == 0 {
            self.start_idle(conn_id.to_owned(), gen);
        }
    }

    fn grant(
        entry: &mut PoolEntry,
        tx: &mpsc::UnboundedSender<ActorMsg>,
        conn_id: String,
        handle: Arc<PoolHandle>,
        reply: oneshot::Sender<Result<Lease, Error>>,
    ) {
        if let Some(stop) = entry.stop_idle.take() {
            stop.cancel();
        }
        entry.leases += 1;
        let lease = Lease { conn_id, gen: entry.gen, handle, tx: tx.clone(), released: false };
        let _ = reply.send(Ok(lease));
    }

    fn on_release(&mut self, conn_id: &str, gen: u64) {
        let start_idle = if let Some(entry) = self.entries.get_mut(conn_id) {
            if entry.gen != gen || entry.leases == 0 {
                false
            } else {
                entry.leases -= 1;
                entry.leases == 0 && entry.handle.is_some()
            }
        } else {
            false
        };
        if start_idle {
            self.start_idle(conn_id.to_owned(), gen);
        }
    }

    fn start_idle(&mut self, conn_id: String, gen: u64) {
        let (Some(db), Some(pools)) = (self.db.upgrade(), self.pools.upgrade()) else { return };
        let Some(entry) = self.entries.get_mut(&conn_id) else { return };
        if entry.gen != gen || entry.leases > 0 {
            return;
        }
        if let Some(old) = entry.stop_idle.take() {
            old.cancel();
        }
        let stop = entry.cancel_open.child_token();
        entry.stop_idle = Some(stop.clone());
        let deadline = db.parts.clock.now() + POOL_IDLE_TIMEOUT;
        let (clock, tx) = (Arc::clone(&db.parts.clock), self.tx.clone());
        pools.tasks.spawn(idle_timer(clock, deadline, stop, tx, conn_id, gen));
    }

    fn on_idle_expired(&mut self, conn_id: &str, gen: u64) {
        let should_close = self.entries.get(conn_id).is_some_and(|e| e.gen == gen && e.leases == 0);
        if should_close {
            self.close_entry(conn_id, Error::new(Code::Unavailable, "the database connection was closed"));
        }
    }

    fn close_entry(&mut self, conn_id: &str, waiter_err: Error) {
        let Some(entry) = self.entries.remove(conn_id) else { return };
        if let Some(stop) = entry.stop_idle {
            stop.cancel();
        }
        entry.cancel_open.cancel();
        if let Some(handle) = entry.handle {
            handle.close();
        }
        if let Some(pools) = self.pools.upgrade() {
            pools.unregister_live_handle(conn_id, entry.gen);
            pools.unregister_password(conn_id, entry.gen);
        }
        for w in entry.waiters {
            let _ = w.send(Err(Error::new(waiter_err.code(), waiter_err.message())));
        }
    }
}

async fn idle_timer(
    clock: Arc<dyn Clock>,
    deadline: SystemTime,
    stop: CancellationToken,
    tx: mpsc::WeakUnboundedSender<ActorMsg>,
    conn_id: String,
    gen: u64,
) {
    loop {
        let now = clock.now();
        if now >= deadline {
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(ActorMsg::IdleExpired { conn_id, gen });
            }
            return;
        }
        let wait = deadline.duration_since(now).unwrap_or_default().min(IDLE_POLL);
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = stop.cancelled() => return,
        }
    }
}
