//! What one spawn left to kill its tree by and to know its members by, so that
//! [`ProcessHost::kill_now`] reaches a scope, and a child that left its leader's group, as well as
//! the group, and [`ProcessHost::owns_pid`] knows them.
//!
//! [`ProcessHost::kill_now`]: crate::ProcessHost::kill_now
//! [`ProcessHost::owns_pid`]: crate::ProcessHost::owns_pid

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use fugue_platform::errcode::Error;
use rustix::process::{getpgid, Pid};

use crate::cgroup::verify;
use crate::leader::{look_at, State};
use crate::paths::Paths;
use crate::process::Containment;
use crate::signal::{signal_group, signal_own_child, Sig};

/// Passes over a tree without a scope: a child made during one is found by the next.
const PASSES: u32 = 3;

/// One child this host forked, and what is known of its tree.
pub(crate) struct Tree {
    pub(crate) pid: i32,
    /// Set from when the leader's pid, and with it its group's number, may be another process's.
    /// Set and read with the table of leaders held.
    released: AtomicBool,
    /// The scope asked for, looked for while the containment is not known yet.
    pub(crate) asked: OnceLock<(Paths, String)>,
    pub(crate) contained: OnceLock<Containment>,
}

impl Tree {
    pub(crate) fn new(pid: i32) -> Self {
        Self { pid, released: AtomicBool::new(false), asked: OnceLock::new(), contained: OnceLock::new() }
    }

    pub(crate) fn release(&self) {
        self.released.store(true, Ordering::Release);
    }

    pub(crate) fn released(&self) -> bool {
        self.released.load(Ordering::Acquire)
    }

    /// Records who is in a tree without a scope, before its leader dies: a child that left the
    /// group is known by its parent until then.
    pub(crate) fn read(&self) {
        if let Some(Containment::Tracked(tracker)) = self.contained.get() {
            // A read that fails leaves what the sweeps recorded.
            let _ = tracker.snapshot();
        }
    }

    /// Kills the leader and its group. The caller holds the table, so the leader is not reaped
    /// meanwhile.
    pub(crate) fn kill_leader(&self) {
        if self.released() || look_at(self.pid) == State::Lost {
            return;
        }
        if self.contained.get().is_none() {
            let scope = self.asked.get().and_then(|(paths, unit)| verify(paths.cgroup_root(), paths.proc_root(), self.pid, unit));
            if let Some(scope) = scope {
                let _ = scope.kill(0);
            }
        }
        let _ = signal_group(self.pid, Sig::KILL);
        let _ = signal_own_child(self.pid, Sig::KILL);
    }

    /// Kills what is not in the leader's group, also once the leader is reaped.
    pub(crate) fn kill_rest(&self) {
        match self.contained.get() {
            Some(Containment::Scope(scope)) => {
                let _ = scope.kill(0);
            }
            Some(Containment::Tracked(tracker)) => {
                if let Some(scope) = tracker.asked_scope() {
                    let _ = scope.kill(0);
                }
                for _ in 0..PASSES {
                    let _ = tracker.signal(Sig::KILL);
                    if !tracker.has_live_descendants() {
                        break;
                    }
                    // What was just killed is still on its way out.
                    std::thread::yield_now();
                }
            }
            None => {}
        }
    }

    /// Whether `pid` belongs to this tree. Until the tree is contained its group is all that is
    /// known of it, and only while the group's number is surely still the leader's.
    pub(crate) fn owns(&self, pid: i32) -> Result<bool, Error> {
        if let Some(containment) = self.contained.get() {
            return containment.owns_pid(pid);
        }
        let group = || Pid::from_raw(pid).and_then(|pid| getpgid(Some(pid)).ok()).map(|group| group.as_raw_nonzero().get());
        Ok(!self.released() && (pid == self.pid || group() == Some(self.pid)))
    }

    /// Whether nothing is left to kill.
    pub(crate) fn gone(&self) -> bool {
        self.released()
            && match self.contained.get() {
                Some(Containment::Scope(scope)) => scope.is_empty(),
                Some(Containment::Tracked(tracker)) => tracker.ended(),
                None => true,
            }
    }
}
