//! One kill among the processes a host adopted (FUG-655). Linux only.

use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use fugue_platform::children::{ended, stat, Own, Stat};

use crate::adopt::{listed_children, me, pids, same_unit};
use crate::environ::Says;
use crate::signal::{signal_verified, Sig};

/// How long a kill on the way out goes on: what a killed process leaves is adopted in turn.
const KILL_WAIT: Duration = Duration::from_millis(500);
/// Nothing to kill for this long, over more than one read, ends the kill: a process that
/// hands itself on can be missed by a read.
const SETTLE: Duration = Duration::from_millis(20);

/// Whether `pid` still is where the host is. One that was moved to a unit of its own, as a
/// desktop does with what it launches, would not have been in a vendor's scope either.
fn beside_host(pid: i32) -> bool {
    same_unit(Path::new(&format!("/proc/{pid}/cgroup")), Path::new("/proc/self/cgroup"))
}

/// Asked right before a kill: whether the number still is that process, and beside the host.
pub(crate) fn may_kill(now: io::Result<Stat>, start: u64, beside: bool) -> bool {
    beside && now.is_ok_and(|now| now.start == start)
}

/// One kill of the children of this process that `picks` names, and then of what they leave
/// to it, a read at a time. A listed child is never one of them, and nothing that is not a
/// child is signalled.
pub(crate) struct Kill {
    pub(crate) deadline: Instant,
    /// The last read that found something going on, and the reads since.
    pub(crate) since: Instant,
    pub(crate) quiet: u32,
    /// The last read that found one to kill.
    pub(crate) seen: Option<Instant>,
    /// Those `picks` said no to, by pid and start. The answer stands while it cannot be asked.
    left: HashSet<(i32, u64)>,
    /// Whether one that could never be asked dies with the last read.
    unsure_die: bool,
}

impl Kill {
    pub(crate) fn new(unsure_die: bool) -> Self {
        let now = Instant::now();
        Self { deadline: now + KILL_WAIT, since: now, quiet: 0, seen: None, left: HashSet::new(), unsure_die }
    }

    /// One read. `Some` ends the kill: `false` if some are still there at [`KILL_WAIT`].
    pub(crate) fn round(&mut self, own: &Own, picks: &impl Fn(&Path) -> Says) -> Option<bool> {
        let last = Instant::now() >= self.deadline;
        // The kernel's own list is short: a read of it is over before one generation of what
        // hands itself on.
        let listed = listed_children(Path::new("/proc")).unwrap_or_else(|| pids().collect());
        let (mut active, mut found) = (false, false);
        for pid in listed {
            // One that is gone or ended by now may have handed itself on.
            let Ok(now) = stat(pid) else {
                active = true;
                continue;
            };
            if now.ppid != me() || own.holds(pid, now.start) {
                continue;
            }
            if now.zombie {
                active = true;
                continue;
            }
            let says = match beside_host(pid).then(|| picks(Path::new(&format!("/proc/{pid}")))) {
                Some(Says::NotYet) if self.left.contains(&(pid, now.start)) => Says::No,
                Some(Says::NotYet) if last && self.unsure_die => Says::Yes,
                Some(says) => says,
                None => Says::No,
            };
            match says {
                Says::Yes => {
                    let _ = signal_verified(pid, Sig::KILL, || may_kill(stat(pid), now.start, beside_host(pid)));
                    (active, found) = (true, true);
                }
                Says::NotYet => active = true,
                Says::No => {
                    self.left.insert((pid, now.start));
                    active |= ended(Path::new("/proc"), pid);
                }
            }
        }
        if found {
            self.seen = Some(Instant::now());
        }
        if active {
            (self.since, self.quiet) = (Instant::now(), 0);
        } else {
            self.quiet += 1;
            if self.quiet > 1 && self.since.elapsed() >= SETTLE {
                return Some(true);
            }
        }
        // What only came and went may be any child's: an unrelated one that ends keeps the
        // reads from being quiet, and says nothing about these.
        last.then(|| self.seen.is_none_or(|at| at.elapsed() >= SETTLE))
    }
}
