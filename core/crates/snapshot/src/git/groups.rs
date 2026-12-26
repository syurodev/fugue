//! The process groups of the commands of one engine that are under way. Each command has a group
//! of its own, so a host that is forced to end would leave them running: a clean-up among them
//! could then prune objects the next host had just written.

use std::collections::HashSet;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rustix::process::{kill_process_group, Pid, Signal};
use tokio::process::{Child, Command};

#[derive(Debug, Default)]
struct State {
    ended: bool,
    running: HashSet<i32>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Groups(Arc<Mutex<State>>);

/// The place of one command among them, left when it is dropped.
pub(crate) struct Member {
    groups: Groups,
    id: Option<i32>,
}

impl Drop for Member {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.groups.lock().running.remove(&id);
        }
    }
}

impl Groups {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts `command`, which has a group of its own. None starts after [`Groups::end`].
    pub(crate) fn spawn(&self, command: &mut Command) -> io::Result<(Child, Member)> {
        // Held over the spawn, so that an end at that moment does not miss the command.
        let mut state = self.lock();
        if state.ended {
            return Err(io::Error::other("the host is ending"));
        }
        let child = command.spawn()?;
        let id = child.id().and_then(|id| i32::try_from(id).ok());
        state.running.extend(id);
        Ok((child, Member { groups: self.clone(), id }))
    }

    /// Asks every command under way to end and lets none start after. It neither waits nor needs
    /// the runtime. SIGTERM, on which git removes its lock files: the Go host does not clear those
    /// that a killed git leaves.
    pub(crate) fn end(&self) {
        let mut state = self.lock();
        state.ended = true;
        for group in state.running.iter().filter_map(|id| Pid::from_raw(*id)) {
            // Nothing to do if the group is already gone.
            let _ = kill_process_group(group, Signal::TERM);
        }
    }
}
