//! Which processes belong to a vendor session, from the spawn on until their tree is verified
//! empty. The Host API refuses them as clients: they could answer their own approval requests or
//! reach the vault. Only what can be told to belong is refused: see the limit of a host without
//! scopes in `docs/ports.md`. The port of `vendor_peer_check.go`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_process::{in_recorded_group, Identity};
use fugue_vendor_contract::PeerOwner;
use tokio::sync::watch;

/// How long a check waits for a spawn that has not registered its processes yet.
const SPAWN_WAIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    next: u64,
    /// Spawned and not yet installed as a session, with the session it is spawned for.
    pending: HashMap<u64, (String, Arc<dyn PeerOwner>)>,
    /// Ended without a proof that the tree is gone.
    retained: Vec<Arc<dyn PeerOwner>>,
    /// Recorded leaders whose tree could not be confirmed gone: of this run or an earlier one.
    orphans: Vec<Identity>,
}

pub(super) struct Owners {
    state: Mutex<State>,
    /// The spawns between their start and their registration.
    spawning: watch::Sender<usize>,
}

/// One spawn whose processes are not registered yet. Registering or dropping it ends that.
pub(super) struct Spawning {
    owners: Arc<Owners>,
    session: String,
    open: bool,
}

impl Owners {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self { state: Mutex::default(), spawning: watch::Sender::new(0) })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn spawning(self: &Arc<Self>, session: &str) -> Spawning {
        self.spawning.send_modify(|count| *count += 1);
        Spawning { owners: Arc::clone(self), session: session.to_owned(), open: true }
    }

    /// The session of `key` is installed or gone; a tree not known to be empty stays refused.
    pub(super) fn settle(&self, key: u64, installed: bool) {
        {
            // Retained in the same step: a check in between must find it in one of the two.
            let mut state = self.state();
            let Some((_, owner)) = state.pending.remove(&key) else { return };
            if !installed {
                state.retained.push(owner);
            }
        }
        self.prune();
    }

    /// What is left in the group of this leader is refused as a client while the group has
    /// members (FUG-655): a host restart leaves no handle on it.
    pub(super) fn orphaned(&self, leader: Identity) {
        let mut state = self.state();
        if !state.orphans.contains(&leader) {
            state.orphans.push(leader);
        }
    }

    fn in_orphaned_group(&self, pid: i32) -> Result<bool, Error> {
        let orphans = self.state().orphans.clone();
        for leader in orphans {
            match in_recorded_group(&leader, pid)? {
                Some(true) => return Ok(true),
                Some(false) => {}
                None => self.state().orphans.retain(|held| *held != leader),
            }
        }
        Ok(false)
    }

    pub(super) fn retain(&self, owner: Arc<dyn PeerOwner>) {
        self.state().retained.push(owner);
        self.prune();
    }

    /// Forgets the retained trees that are verified empty. The trees are read outside the lock.
    fn prune(&self) {
        let retained = self.state().retained.clone();
        let empty: Vec<_> = retained.into_iter().filter(|owner| matches!(owner.tree_empty(), Ok(true))).collect();
        self.state().retained.retain(|owner| !empty.iter().any(|gone| Arc::ptr_eq(gone, owner)));
    }

    /// Whether `pid` belongs to a vendor tree, among the registered owners and `live`. A tree
    /// that cannot be read, and a spawn that does not register in time, are errors: the caller
    /// refuses.
    pub(super) async fn owns(&self, pid: i32, live: impl Fn() -> Vec<Arc<dyn PeerOwner>>) -> Result<bool, Error> {
        self.registered().await?;
        // The live ones are read after the pending ones: an owner moves from pending to live.
        let pending: Vec<Arc<dyn PeerOwner>> = self.state().pending.values().map(|(_, owner)| Arc::clone(owner)).collect();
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
        self.in_orphaned_group(pid)
    }

    /// Whether `pid` belongs to the tree of `session`: the one spawned for it and not installed
    /// yet, or `live`. A retained and an orphaned tree are no session's. Errors as [`Self::owns`].
    pub(super) async fn session_owns(&self, session: &str, pid: i32, live: impl Fn() -> Option<Arc<dyn PeerOwner>>) -> Result<bool, Error> {
        self.registered().await?;
        let pending: Vec<Arc<dyn PeerOwner>> =
            self.state().pending.values().filter(|(id, _)| id == session).map(|(_, owner)| Arc::clone(owner)).collect();
        for owner in pending.into_iter().chain(live()) {
            if owner.owns_pid(pid)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Waits until every spawn under way has registered its processes.
    async fn registered(&self) -> Result<(), Error> {
        let mut spawning = self.spawning.subscribe();
        let settled = tokio::time::timeout(SPAWN_WAIT, spawning.wait_for(|count| *count == 0)).await;
        match settled {
            Ok(Ok(_)) => Ok(()),
            _ => Err(Error::new(Code::DeadlineExceeded, "timed out waiting for in-flight vendor spawn registration")),
        }
    }
}

impl Spawning {
    /// Registers the spawned processes and returns their key.
    pub(super) fn register(mut self, owner: Arc<dyn PeerOwner>) -> u64 {
        let key = {
            let mut state = self.owners.state();
            state.next += 1;
            let key = state.next;
            state.pending.insert(key, (std::mem::take(&mut self.session), owner));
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// Looks, while its tree is read, whether the registry still knows any owner.
    struct Looking {
        owners: Arc<Owners>,
        missed: AtomicBool,
    }

    impl PeerOwner for Looking {
        fn identity(&self) -> Identity {
            Identity::default()
        }

        fn owns_pid(&self, _pid: i32) -> Result<bool, Error> {
            Ok(false)
        }

        fn tree_empty(&self) -> Result<bool, Error> {
            let state = self.owners.state();
            if state.pending.is_empty() && state.retained.is_empty() {
                self.missed.store(true, Ordering::SeqCst);
            }
            Ok(false)
        }
    }

    /// A tree of one process, or one that cannot be read.
    struct One(Option<i32>);

    impl PeerOwner for One {
        fn identity(&self) -> Identity {
            Identity::default()
        }

        fn owns_pid(&self, pid: i32) -> Result<bool, Error> {
            self.0.map(|own| own == pid).ok_or_else(|| Error::new(Code::Internal, "unreadable"))
        }

        fn tree_empty(&self) -> Result<bool, Error> {
            Ok(false)
        }
    }

    fn one(pid: i32) -> Arc<dyn PeerOwner> {
        Arc::new(One(Some(pid)))
    }

    #[tokio::test]
    async fn a_session_owns_its_own_pending_and_live_trees_alone() {
        let owners = Owners::new();
        owners.spawning("a").register(one(10));
        owners.spawning("b").register(one(20));
        let ended = owners.spawning("a").register(one(30));
        owners.settle(ended, false);
        assert!(owners.session_owns("a", 10, || None).await.unwrap());
        assert!(owners.session_owns("a", 40, || Some(one(40))).await.unwrap());
        assert!(!owners.session_owns("a", 20, || None).await.unwrap(), "another session's spawn");
        assert!(owners.owns(30, Vec::new).await.unwrap(), "a retained tree is no client");
        assert!(!owners.session_owns("a", 30, || None).await.unwrap(), "and no session's");
        assert!(owners.session_owns("c", 10, || Some(Arc::new(One(None)))).await.is_err(), "an unreadable tree");
    }

    #[test]
    fn an_owner_is_never_out_of_the_registry_while_its_tree_is_read() {
        let owners = Owners::new();
        let owner = Arc::new(Looking { owners: Arc::clone(&owners), missed: AtomicBool::new(false) });
        let key = owners.spawning("s").register(Arc::clone(&owner) as Arc<dyn PeerOwner>);
        owners.settle(key, false);
        assert!(!owner.missed.load(Ordering::SeqCst));
        assert_eq!(owners.state().retained.len(), 1);
    }
}
