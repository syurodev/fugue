//! One kill among the processes a host adopted (FUG-655). Linux only.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use fugue_platform::children::{ended, stat, Own, Stat};

use crate::adopt::{listed_children, me, pids};
use crate::environ::Says;
use crate::signal::{signal_verified, Sig};

/// How long a kill on the way out goes on: what a killed process leaves is adopted in turn.
pub(crate) const KILL_WAIT: Duration = Duration::from_millis(500);
/// How long of that a process that does not tell is asked again. Starting a program takes a few
/// milliseconds, some tens of them on a loaded machine.
pub(crate) const ASK_WAIT: Duration = Duration::from_millis(100);
/// Nothing to kill for this long, over more than one read, ends the kill: a process that
/// hands itself on can be missed by a read.
pub(crate) const SETTLE: Duration = Duration::from_millis(20);

/// Whether `pid` still is where the host is, `None` if that cannot be read. One that was moved to
/// a unit of its own, as a desktop does with what it launches, would not have been in a vendor's
/// scope either.
fn beside_host(pid: i32) -> Option<bool> {
    let unit = |of: String| fs::read(of).ok();
    Some(unit(format!("/proc/{pid}/cgroup"))? == unit("/proc/self/cgroup".to_owned())?)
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
    /// Until when one that does not tell is asked again: [`ASK_WAIT`] from the first read, for
    /// the whole kill, so that what such a process leaves is not waited for in turn.
    ask_until: Option<Instant>,
    /// The last read that found something going on, and the reads since.
    since: Instant,
    pub(crate) quiet: u32,
    /// The last read that found one to kill.
    pub(crate) seen: Option<Instant>,
    /// Those `picks` said no to, by pid and start. The answer stands while it cannot be asked.
    left: HashSet<(i32, u64)>,
    /// Whether one that never told is killed.
    unsure_die: bool,
    /// Whether a child still is where the host is.
    pub(crate) beside: fn(i32) -> Option<bool>,
}

impl Kill {
    pub(crate) fn new(unsure_die: bool, at: Instant) -> Self {
        let (deadline, left) = (at + KILL_WAIT, HashSet::new());
        Self { deadline, ask_until: None, since: at, quiet: 0, seen: None, left, unsure_die, beside: beside_host }
    }

    /// What to do about one that does not tell at the read made at `at`. At the last read none
    /// is waited for.
    fn untold(&mut self, of: (i32, u64), at: Instant) -> Says {
        let asking = self.ask_until.is_some_and(|until| at < until) && at < self.deadline;
        match () {
            () if self.left.contains(&of) => Says::No,
            () if asking => Says::NotYet,
            () if self.unsure_die => Says::Yes,
            () => Says::No,
        }
    }

    /// One read, made at `at`. `Some` ends the kill: `false` if some are still there at
    /// [`KILL_WAIT`].
    pub(crate) fn round(&mut self, own: &Own, picks: &impl Fn(&Path) -> Says, at: Instant) -> Option<bool> {
        // The kernel's own list is short: a read of it is over before one generation of what
        // hands itself on.
        let listed = listed_children(Path::new("/proc")).unwrap_or_else(|| pids().collect());
        self.read(listed, own, picks, at)
    }

    /// [`Kill::round`] over the processes that `listed` names.
    pub(crate) fn read(&mut self, listed: Vec<i32>, own: &Own, picks: &impl Fn(&Path) -> Says, at: Instant) -> Option<bool> {
        self.ask_until.get_or_insert(at + ASK_WAIT);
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
            let (of, beside) = ((pid, now.start), (self.beside)(pid));
            // `None`: it was moved to a unit of its own.
            let said = (beside != Some(false)).then(|| picks(Path::new(&format!("/proc/{pid}"))));
            if said == Some(Says::No) {
                self.left.insert(of);
            }
            let says = match said {
                None => Says::No,
                // A yes about one that may have been moved is not to be acted on at once.
                Some(Says::Yes) if beside.is_none() => self.untold(of, at),
                Some(Says::NotYet) => self.untold(of, at),
                Some(said) => said,
            };
            match says {
                Says::Yes => {
                    // Where it cannot be read an exit goes on, and a stop does not.
                    let beside = || (self.beside)(pid).unwrap_or(self.unsure_die);
                    let _ = signal_verified(pid, Sig::KILL, || may_kill(stat(pid), now.start, beside()));
                    (active, found) = (true, true);
                }
                Says::NotYet => active = true,
                Says::No => active |= ended(Path::new("/proc"), pid),
            }
        }
        if found {
            self.seen = Some(at);
        }
        if active {
            (self.since, self.quiet) = (at, 0);
        } else {
            self.quiet += 1;
            if self.quiet > 1 && at.duration_since(self.since) >= SETTLE {
                return Some(true);
            }
        }
        // What only came and went may be any child's: an unrelated one that ends keeps the
        // reads from being quiet, and says nothing about these.
        let last = at >= self.deadline;
        last.then(|| self.seen.is_none_or(|seen| at.duration_since(seen) >= SETTLE))
    }
}
