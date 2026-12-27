//! The children this host forked, and the gate that shuts before an exit which
//! stops nothing: once [`ProcessHost::closing`] is cancelled nothing more starts, and no child is
//! left off the list.
//!
//! The table lock is never held across a fork or an await, so who takes it gets it at once.

use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::process::Child;

use crate::error::Kind;
use crate::host::ProcessHost;
use crate::kill::Tree;
use crate::leader::Unowned;
use crate::paths::Paths;
use crate::process::Containment;

/// The longest [`ProcessHost::kill_now`] waits for a fork under way.
const FORK_WAIT: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct Leaders {
    table: Mutex<Table>,
    /// Told when a fork under way has ended.
    forked: Condvar,
    /// One fork at a time: where pipes cannot be made close-on-exec at once (macOS), a child
    /// forked by another spawn would keep them.
    one_fork: Mutex<()>,
}

#[derive(Default)]
struct Table {
    /// Every tree not known to be gone. A leader not released is not reaped, so its pid and
    /// group number are still its own.
    trees: Vec<Arc<Tree>>,
    forking: bool,
}

/// Releases a leader's numbers when dropped, which must be before its pid is given back.
pub(crate) struct Listed {
    host: ProcessHost,
    tree: Option<Arc<Tree>>,
}

impl Listed {
    /// The scope this child was asked into.
    pub(crate) fn ask(&self, paths: Paths, unit: String) {
        if let Some(tree) = &self.tree {
            // Set once, by the spawn that made the tree.
            let _ = tree.asked.set((paths, unit));
        }
    }

    pub(crate) fn contain(&self, containment: Containment) {
        if let Some(tree) = &self.tree {
            let _ = tree.contained.set(containment);
        }
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        // Waits for a kill that is signalling the leaders.
        let _table = self.host.table();
        if let Some(tree) = &self.tree {
            tree.release();
        }
    }
}

fn closed() -> Error {
    Error::new(Code::Canceled, "process start refused: the host is closing")
}

impl ProcessHost {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.leaders.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `start`, which forks a child, and lists the child. Once the host closes nothing is
    /// started, and a child forked while it closed is killed.
    pub(crate) fn fork(&self, start: impl FnOnce() -> io::Result<Child>) -> Result<Child, Error> {
        self.prune();
        let _one = self.0.leaders.one_fork.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut table = self.table();
            if self.0.closing.is_cancelled() {
                return Err(closed());
            }
            table.forking = true;
        }
        let started = start();
        let mut table = self.table();
        table.forking = false;
        self.0.leaders.forked.notify_all();
        let child = started.map_err(|err| Kind::StartFailed.because(err.kind()))?;
        if self.0.closing.is_cancelled() {
            // Killed before the table is let go, so before a waiting `kill_now` goes on.
            drop(Unowned(Some(child)));
            return Err(closed());
        }
        if let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()).filter(|pid| *pid > 1) {
            table.trees.push(Arc::new(Tree::new(pid)));
        }
        Ok(child)
    }

    /// The guard of a child that [`ProcessHost::fork`] listed.
    pub(crate) fn listed(&self, pid: i32) -> Listed {
        let tree = self.table().trees.iter().find(|tree| tree.pid == pid && !tree.released()).cloned();
        Listed { host: self.clone(), tree }
    }

    /// Forgets the trees that are gone. They are asked with the table let go: the answer is read
    /// from the system.
    fn prune(&self) {
        let trees = self.table().trees.clone();
        let gone: Vec<_> = trees.into_iter().filter(|tree| tree.gone()).collect();
        self.table().trees.retain(|tree| !gone.iter().any(|ended| Arc::ptr_eq(ended, tree)));
    }

    /// Whether `pid` belongs to a tree this host spawned and has not seen gone, a short command's
    /// included. As for one process, a tree that cannot be read is an error. A host that adopts
    /// orphans ([`crate::adopt_orphans`]) also counts every descendant of its own.
    pub fn owns_pid(&self, pid: i32) -> Result<bool, Error> {
        if crate::adopt::descends(pid).map_err(|err| Kind::IdentityMismatch.because(format_args!("read the parents: {}", err.kind())))? {
            return Ok(true);
        }
        self.prune();
        // Read with the table let go: the answer comes from the system.
        let trees = self.table().trees.clone();
        for tree in trees {
            if tree.owns(pid)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// For a host about to exit without stopping anything: cancels [`ProcessHost::closing`], so
    /// that nothing more starts, and kills every tree not known to be gone: its scope, or the
    /// leader's group and the children tracked outside it, and what the host adopted and its own
    /// commands did not leave. No runtime is needed. It waits for a fork under way, at most a
    /// second: a fork held longer kills its own child when it returns, if the process is still
    /// there. `false`: not all of the adopted ones could be killed.
    pub fn kill_now(&self) -> bool {
        self.0.closing.cancel();
        let waited = self.0.leaders.forked.wait_timeout_while(self.table(), FORK_WAIT, |table| table.forking);
        let trees = waited.unwrap_or_else(PoisonError::into_inner).0.trees.clone();
        trees.iter().for_each(|tree| tree.read());
        {
            // Held over the signals: a leader is released before its pid is given back.
            let _table = self.table();
            trees.iter().for_each(|tree| tree.kill_leader());
        }
        trees.iter().for_each(|tree| tree.kill_rest());
        crate::adopt::kill_adopted()
    }
}
