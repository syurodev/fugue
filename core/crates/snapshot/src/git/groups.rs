//! The process groups of the commands of one engine that are under way. Each command has a group
//! of its own, so a host that is forced to end would leave them running: a clean-up among them
//! could then prune objects the next host had just written.

use std::collections::HashSet;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use fugue_platform::children;
use rustix::process::{kill_process_group, test_kill_process_group, waitid, Pid, Signal, WaitId, WaitIdOptions};
use tokio::process::{Child, Command};

/// How long a command is waited for after it was asked to end, before it is killed.
const END_WAIT: Duration = Duration::from_secs(1);
const LOOK_EVERY: Duration = Duration::from_millis(10);

#[derive(Debug, Default)]
struct State {
    ended: bool,
    running: HashSet<i32>,
}

#[derive(Debug, Default)]
struct Shared {
    state: Mutex<State>,
    /// Told when a command leaves, for an end that waits for it.
    left: Condvar,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Groups(Arc<Shared>);

/// The place of one command among them, left when it is dropped.
pub(crate) struct Member {
    groups: Groups,
    id: Option<i32>,
}

impl Drop for Member {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.groups.lock().running.remove(&id);
            self.groups.0.left.notify_all();
        }
    }
}

impl Groups {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts `command`, which has a group of its own. None starts after [`Groups::end`].
    pub(crate) fn spawn(&self, command: &mut Command) -> io::Result<(Child, Member)> {
        // Held over the spawn, so that an end at that moment does not miss the command.
        let mut state = self.lock();
        if state.ended {
            return Err(io::Error::other("the host is ending"));
        }
        let child = children::spawn(command)?;
        let id = child.id().and_then(|id| i32::try_from(id).ok());
        state.running.extend(id);
        Ok((child, Member { groups: self.clone(), id }))
    }

    /// Ends every command under way and lets none start after. It does not need the runtime, and
    /// blocks for at most [`END_WAIT`].
    pub(crate) fn end(&self) {
        self.end_within(END_WAIT);
    }

    /// Asks with SIGTERM, on which git removes its lock files, and kills what has not ended after
    /// `wait`. A git that ran on after this host is gone would remove, by name, the lock file that
    /// the next host's git had taken meanwhile; a killed one removes nothing, and the next host
    /// clears what it left.
    pub(crate) fn end_within(&self, wait: Duration) {
        let mut state = self.lock();
        state.ended = true;
        let mut under_way: Vec<Pid> = state.running.iter().filter_map(|id| Pid::from_raw(*id)).collect();
        for command in &under_way {
            // Nothing to do if the group is already gone.
            let _ = kill_process_group(*command, Signal::TERM);
        }
        let until = Instant::now() + wait;
        loop {
            under_way.retain(|command| goes_on(*command));
            if under_way.is_empty() || Instant::now() >= until {
                break;
            }
            // Released meanwhile, so that a command that ended can leave. The bound is for one
            // that ended and whose owner has not said so.
            state = self.0.left.wait_timeout(state, LOOK_EVERY).unwrap_or_else(PoisonError::into_inner).0;
        }
        for command in under_way {
            let _ = kill_process_group(command, Signal::KILL);
        }
    }
}

/// Whether there is still something of the group of the child `command` to wait for. A group whose
/// number may have been given out again is never signalled.
fn goes_on(command: Pid) -> bool {
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(command), options) {
        Ok(None) => true,
        // It ended and was not reaped, so it holds its number: what it left in its group is
        // killed now, before it is reaped. Nothing to do if that is nothing.
        Ok(Some(_)) => {
            let _ = kill_process_group(command, Signal::KILL);
            false
        }
        // Its owner reaped it. The number stays its own for as long as the group has a member.
        Err(_) => test_kill_process_group(command).is_ok(),
    }
}
