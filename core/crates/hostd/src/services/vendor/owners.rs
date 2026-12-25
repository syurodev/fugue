//! Which processes belong to a vendor session, from the spawn on until their tree is verified
//! empty. The Host API refuses them as clients: they could answer their own approval requests or
//! reach the vault. The port of `vendor_peer_check.go`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::PeerOwner;
use tokio::sync::watch;

/// How long a check waits for a spawn that has not registered its processes yet.
const SPAWN_WAIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    next: u64,
    /// Spawned and not yet installed as a session.
    pending: HashMap<u64, Arc<dyn PeerOwner>>,
    /// Ended without a proof that the tree is gone.
    retained: Vec<Arc<dyn PeerOwner>>,
}

pub(super) struct Owners {
    state: Mutex<State>,
    /// The spawns between their start and their registration.
    spawning: watch::Sender<usize>,
}

/// One spawn whose processes are not registered yet. Registering or dropping it ends that.
pub(super) struct Spawning {
    owners: Arc<Owners>,
    open: bool,
}

impl Owners {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self { state: Mutex::default(), spawning: watch::Sender::new(0) })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn spawning(self: &Arc<Self>) -> Spawning {
        self.spawning.send_modify(|count| *count += 1);
        Spawning { owners: Arc::clone(self), open: true }
    }

    /// The session of `key` is installed or gone; a tree not known to be empty stays refused.
    pub(super) fn settle(&self, key: u64, installed: bool) {
        let Some(owner) = self.state().pending.remove(&key) else { return };
        if !installed {
            self.retain(owner);
        }
    }

    pub(super) fn retain(&self, owner: Arc<dyn PeerOwner>) {
        if !matches!(owner.tree_empty(), Ok(true)) {
            self.state().retained.push(owner);
        }
    }

    /// Whether `pid` belongs to a vendor tree, among the registered owners and `live`. A tree
    /// that cannot be read, and a spawn that does not register in time, are errors: the caller
    /// refuses.
    pub(super) async fn owns(&self, pid: i32, live: impl Fn() -> Vec<Arc<dyn PeerOwner>>) -> Result<bool, Error> {
        let mut spawning = self.spawning.subscribe();
        let settled = tokio::time::timeout(SPAWN_WAIT, spawning.wait_for(|count| *count == 0)).await;
        if !matches!(settled, Ok(Ok(_))) {
            return Err(Error::new(Code::DeadlineExceeded, "timed out waiting for in-flight vendor spawn registration"));
        }
        // The live ones are read after the pending ones: an owner moves from pending to live.
        let pending: Vec<Arc<dyn PeerOwner>> = self.state().pending.values().cloned().collect();
        for owner in pending.iter().chain(live().iter()) {
            if owner.owns_pid(pid)? {
                return Ok(true);
            }
        }
        let retained = self.state().retained.clone();
        for owner in &retained {
            if owner.owns_pid(pid)? {
                return Ok(true);
            }
        }
        let mut empty = Vec::new();
        for owner in retained {
            if owner.tree_empty()? {
                empty.push(owner);
            }
        }
        self.state().retained.retain(|owner| !empty.iter().any(|gone| Arc::ptr_eq(gone, owner)));
        Ok(false)
    }
}

impl Spawning {
    /// Registers the spawned processes and returns their key.
    pub(super) fn register(mut self, owner: Arc<dyn PeerOwner>) -> u64 {
        let key = {
            let mut state = self.owners.state();
            state.next += 1;
            let key = state.next;
            state.pending.insert(key, owner);
            key
        };
        self.open = false;
        self.owners.spawning.send_modify(|count| *count -= 1);
        key
    }
}

impl Drop for Spawning {
    fn drop(&mut self) {
        if self.open {
            self.owners.spawning.send_modify(|count| *count -= 1);
        }
    }
}
