//! The children this host forked and has not reaped, and the gate that shuts before an exit which
//! stops nothing: once [`ProcessHost::closing`] is cancelled nothing more starts, and no child is
//! left off the list.
//!
//! The table lock is never held across a fork or an await, so who takes it gets it at once.

use std::collections::HashSet;
use std::io;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::process::Child;

use crate::error::Kind;
use crate::host::ProcessHost;
use crate::leader::{look_at, State, Unowned};
use crate::signal::{signal_group, signal_own_child, Sig};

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
    /// The leaders not reaped, whose pid and group number are therefore still theirs.
    pids: HashSet<i32>,
    forking: bool,
}

/// Takes a leader off the list when dropped, which must be before its pid is given back.
pub(crate) struct Listed {
    host: ProcessHost,
    pid: i32,
}

impl Drop for Listed {
    fn drop(&mut self) {
        self.host.table().pids.remove(&self.pid);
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
            table.pids.insert(pid);
        }
        Ok(child)
    }

    /// The guard of a child that [`ProcessHost::fork`] listed.
    pub(crate) fn listed(&self, pid: i32) -> Listed {
        Listed { host: self.clone(), pid }
    }

    /// For a host about to exit without stopping anything: cancels [`ProcessHost::closing`], so
    /// that nothing more starts, and sends `SIGKILL` to the group of every unreaped leader. No
    /// runtime is needed. The one wait is for a fork under way, at most a second: a fork held
    /// longer kills its own child when it returns, if the process is still there. A process that
    /// left its leader's group is not reached.
    pub fn kill_now(&self) {
        self.0.closing.cancel();
        let waited = self.0.leaders.forked.wait_timeout_while(self.table(), FORK_WAIT, |table| table.forking);
        // Held over the signals: a leader is taken off the list before its pid is given back.
        let (table, _) = waited.unwrap_or_else(PoisonError::into_inner);
        for &pid in &table.pids {
            if look_at(pid) != State::Lost {
                let _ = signal_group(pid, Sig::KILL);
                let _ = signal_own_child(pid, Sig::KILL);
            }
        }
    }
}
