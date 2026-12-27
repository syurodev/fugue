//! The descendants of one uncontained leader, recorded while their parent chain can still be
//! read, and kept after they re-parent or leave the group.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use rustix::io::Errno;
use rustix::process::{getpgid, Pid};

use crate::cgroup::{verify, Scope};
use crate::paths::Paths;
use crate::signal::{signal_verified, Sig};
use crate::table::{index, recorded, still_runs, Claim, Entry, SweepResult, Table, TokenError};

#[derive(Default)]
struct State {
    /// pid to the start token it had when first seen.
    tracked: HashMap<i32, String>,
    /// Those of `tracked` that are known by their mark alone (FUG-655): the tree is stopped with
    /// them, and they are not taken for it where membership lets a caller in, since a mark can be
    /// copied.
    claimed: HashSet<i32>,
    /// The last look for marked orphans never saw them hold still, so there may be one.
    unsettled: bool,
    sequence: u64,
    merged: u64,
    /// Reads of the table that started and are not applied yet.
    reading: usize,
}

pub(crate) struct Tracker {
    leader: i32,
    pub(crate) table: Arc<dyn Table>,
    state: Mutex<State>,
    pub(crate) stop_only: bool,
    pub(crate) leader_exited: AtomicBool,
    /// The leader is this host's child and not reaped, so its group number is this tree's.
    pub(crate) leader_held: AtomicBool,
    /// What the spawn's environment carries, when the host adopts orphans.
    pub(crate) mark: OnceLock<String>,
    /// The scope asked for and not confirmed in time: it may hold what the table cannot show.
    pub(crate) asked: OnceLock<(Paths, String)>,
    /// That scope, once a later look found the leader in it.
    late: OnceLock<Scope>,
}

/// Reads of the table for one look at the marks, while what is marked hands itself on.
const HANDOFFS: usize = 16;

/// One read of the table, ordered against the others. While one is open the tree does not end:
/// it may have seen a child nobody has recorded yet (FUG-589).
pub(crate) struct Scan {
    tracker: Arc<Tracker>,
    pub(crate) ticket: u64,
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.tracker.lock().reading -= 1;
    }
}

impl Tracker {
    pub(crate) fn new(leader: i32, token: &str, table: Arc<dyn Table>, stop_only: bool) -> Arc<Self> {
        let mut state = State::default();
        if leader > 1 && !token.is_empty() {
            state.tracked.insert(leader, token.to_owned());
        }
        Arc::new(Self {
            leader,
            table,
            state: Mutex::new(state),
            stop_only,
            leader_exited: AtomicBool::new(false),
            leader_held: AtomicBool::new(true),
            mark: OnceLock::new(),
            asked: OnceLock::new(),
            late: OnceLock::new(),
        })
    }

    /// The scope that was asked for, once the leader was seen in it. Looked for at every read of
    /// the table, as the leader's pid tells it only while the leader runs.
    pub(crate) fn asked_scope(&self) -> Option<&Scope> {
        if self.late.get().is_none() {
            let (paths, unit) = self.asked.get()?;
            let found = verify(paths.cgroup_root(), paths.proc_root(), self.leader, unit)?;
            let _ = self.late.set(found);
        }
        self.late.get()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn begin(self: &Arc<Self>) -> Scan {
        let mut state = self.lock();
        state.sequence += 1;
        state.reading += 1;
        Scan { tracker: Arc::clone(self), ticket: state.sequence }
    }

    /// Drops the records whose process exited or whose pid was reused, before ancestry is
    /// propagated, so a reused pid cannot taint new children. A read with a newer ticket can have
    /// listed the table earlier than the one that added a record, so a record is dropped only if
    /// its process is also gone when asked now.
    fn prune(&self, state: &mut State, present: impl Fn(i32, &str) -> bool) {
        let State { tracked, claimed, .. } = state;
        tracked.retain(|&pid, token| pid == self.leader || present(pid, token) || still_runs(&*self.table, pid, token));
        claimed.retain(|pid| tracked.contains_key(pid));
    }

    fn merge_whole(&self, state: &mut State, ticket: u64, by_pid: &HashMap<i32, Entry>) {
        if ticket > state.merged {
            state.merged = ticket;
            self.prune(state, |pid, token| by_pid.get(&pid).is_some_and(|entry| entry.token == token));
        }
        self.adopt(state, by_pid);
    }

    /// Records what a periodic read found. A partial one holds only the processes read this
    /// time, so presence in the listing is what keeps a record.
    pub(crate) fn apply(&self, scan: &Scan, result: &SweepResult) {
        match result {
            SweepResult::Unchanged => {}
            #[cfg(test)]
            SweepResult::Whole(by_pid) => self.merge_whole(&mut self.lock(), scan.ticket, by_pid),
            SweepResult::Partial { entries, listed } => {
                let mut state = self.lock();
                if scan.ticket > state.merged {
                    state.merged = scan.ticket;
                    self.prune(&mut state, |pid, _| listed.contains(&pid));
                }
                let by_pid = index(self.with_leader(entries));
                self.adopt(&mut state, &by_pid);
            }
        }
    }

    /// Adds what descends from the tracked processes. Members of the leader's group are taken
    /// too, while the group is surely the leader's: the leader is held unreaped, or a tracked process
    /// is in the group now. Otherwise the number may name a foreign group.
    fn adopt(&self, state: &mut State, by_pid: &HashMap<i32, Entry>) {
        // First the orphans the host was handed: their own descendants follow below.
        let fresh = self.claim(state, by_pid);
        let by_pid = fresh.as_ref().unwrap_or(by_pid);
        let State { tracked, claimed, .. } = state;
        let candidates = || by_pid.values().any(|entry| entry.pgid == self.leader && !tracked.contains_key(&entry.pid));
        let by_group = self.leader_held.load(Ordering::Acquire)
            || (candidates()
                && self
                    .table
                    .scan()
                    .is_ok_and(|now| now.iter().any(|entry| entry.pgid == self.leader && tracked.get(&entry.pid) == Some(&entry.token))));
        // A parent whose pid now holds another process takes nothing with it; a dead one still does.
        let table = &*self.table;
        let reused = |pid: i32, token: &str| matches!(table.start_token(pid), Ok(now) if now != token);
        merge_descendants(tracked, claimed, self.leader, by_group, by_pid, reused);
        self.drop_moved(state);
        let _ = self.asked_scope();
    }

    /// Takes what carries the mark. A child of the host that ends while it is asked may have
    /// handed itself on to one that the listing does not have, so the table is read again: the
    /// newer listing is returned.
    fn claim(&self, state: &mut State, by_pid: &HashMap<i32, Entry>) -> Option<HashMap<i32, Entry>> {
        let mark = self.mark.get()?;
        let State { tracked, claimed, unsettled, .. } = state;
        let mut fresh: Option<HashMap<i32, Entry>> = None;
        for _ in 0..HANDOFFS {
            *unsettled = false;
            for entry in fresh.as_ref().unwrap_or(by_pid).values() {
                if tracked.contains_key(&entry.pid) {
                    continue;
                }
                match self.table.inherited(entry, mark) {
                    Claim::Mine => {
                        tracked.insert(entry.pid, entry.token.clone());
                        claimed.insert(entry.pid);
                    }
                    Claim::Gone => *unsettled = true,
                    Claim::Other => {}
                }
            }
            if !*unsettled {
                break;
            }
            let Ok(now) = self.table.scan() else { break };
            fresh = Some(index(now));
        }
        fresh
    }

    /// What is known by a mark and has since moved to a unit of its own is left, as it would have
    /// left a scope. Asked again at every read: it can move after it was taken.
    fn drop_moved(&self, state: &mut State) {
        let State { tracked, claimed, .. } = state;
        claimed.retain(|&pid| {
            let stays = !self.table.moved(pid);
            if !stays {
                tracked.remove(&pid);
            }
            stays
        });
    }

    /// Whether the table lists a process of the leader's group other than the leader. A table
    /// that cannot be read says it may.
    pub(crate) fn group_occupied(&self) -> bool {
        // A tracked member answers without reading the whole table.
        let member = |pid: i32| {
            Pid::from_raw(pid).is_some_and(|pid| getpgid(Some(pid)).is_ok_and(|group| group.as_raw_nonzero().get() == self.leader))
        };
        if self.lock().tracked.iter().any(|(&pid, token)| pid != self.leader && member(pid) && still_runs(&*self.table, pid, token)) {
            return true;
        }
        self.table.scan().map_or(true, |now| now.iter().any(|entry| entry.pgid == self.leader && entry.pid != self.leader))
    }

    /// Whether the held leader's group has members. Once the leader is reaped, which happens
    /// only for an empty group, the number says nothing about this tree.
    pub(crate) fn group_survives(&self) -> bool {
        self.leader_held.load(Ordering::Acquire) && self.group_occupied()
    }

    /// Adds the leader's current token to a partial read that names the leader as a parent or a
    /// group, so a reused leader pid is noticed.
    fn with_leader(&self, entries: &[Entry]) -> Vec<Entry> {
        let mut entries = entries.to_vec();
        if entries.iter().any(|entry| entry.ppid == self.leader || entry.pgid == self.leader) {
            if let Ok(token) = self.table.start_token(self.leader) {
                entries.push(Entry { pid: self.leader, ppid: 0, pgid: 0, token });
            }
        }
        entries
    }

    /// Reads the whole table and records it, returning it indexed.
    pub(crate) fn snapshot(self: &Arc<Self>) -> std::io::Result<HashMap<i32, Entry>> {
        let scan = self.begin();
        let by_pid = index(self.table.scan()?);
        self.merge_whole(&mut self.lock(), scan.ticket, &by_pid);
        Ok(by_pid)
    }

    /// Whether the tree is verified empty: the leader was reaped, its group has no member, no
    /// tracked process is alive and no read is in flight. An unreadable process counts as alive.
    pub(crate) fn ended(&self) -> bool {
        if !self.leader_exited.load(Ordering::Acquire) {
            return false;
        }
        let mut state = self.lock();
        self.drop_moved(&mut state);
        // Whatever holds the leader's pid is the leader itself, exited, or not of this tree.
        let dead = !state.unsettled
            && state.reading == 0
            && state.tracked.iter().all(|(&pid, token)| pid == self.leader || !still_runs(&*self.table, pid, token));
        drop(state);
        // Asked last: it reads the whole table.
        dead && !self.group_survives()
    }

    /// Whether a tracked record is of a process that may run. A process the listing left out,
    /// because it could not be read, is asked again.
    fn alive(&self, by_pid: &HashMap<i32, Entry>, pid: i32, token: &str) -> bool {
        by_pid.get(&pid).map_or_else(|| still_runs(&*self.table, pid, token), |entry| entry.token == token)
    }

    /// The tracked processes other than the leader that may run, with their tokens, and whether
    /// another read is unapplied, both under one lock. `None` is a table that cannot be read.
    fn live_descendants(self: &Arc<Self>) -> Option<(Vec<(i32, String)>, bool)> {
        let by_pid = self.snapshot().ok()?;
        let state = self.lock();
        let live = state.tracked.iter().filter(|&(&pid, token)| pid != self.leader && pid > 1 && self.alive(&by_pid, pid, token));
        Some((live.map(|(&pid, token)| (pid, token.clone())).collect(), state.reading > 0 || state.unsettled))
    }

    /// An unreadable table counts as survivors, so escalation goes on, and so does a read that
    /// may have seen a child nobody has recorded yet (FUG-589).
    pub(crate) fn has_live_descendants(self: &Arc<Self>) -> bool {
        self.live_descendants().is_none_or(|(live, reading)| reading || !live.is_empty())
    }

    /// Sends `signal` to every live tracked descendant, verifying each as it is signalled. An
    /// unreadable table gives nothing to signal and does not end the escalation.
    pub(crate) fn signal(self: &Arc<Self>, signal: Sig) -> Result<(), (i32, Errno)> {
        let mut refused = Ok(());
        let live = self.live_descendants().map(|(live, _)| live).unwrap_or_default();
        let claimed = self.lock().claimed.clone();
        for (pid, token) in live {
            let verify = || recorded(&*self.table, pid, &token) == Ok(true) && !(claimed.contains(&pid) && self.table.moved(pid));
            if let Err(err) = signal_verified(pid, signal, verify) {
                // XNU answers "not permitted" for a process that just became a zombie.
                if !(err == Errno::PERM && self.table.start_token(pid) == Err(TokenError::NotLive)) {
                    refused = Err((pid, err));
                }
            }
        }
        refused
    }

    /// Whether no tracked process is alive, the leader included.
    pub(crate) fn is_empty(self: &Arc<Self>) -> std::io::Result<bool> {
        let by_pid = self.snapshot()?;
        let state = self.lock();
        let mut tracked = state.tracked.iter().filter(|(pid, _)| **pid > 1);
        Ok(!state.unsettled && state.reading == 0 && !tracked.any(|(&pid, token)| self.alive(&by_pid, pid, token)))
    }

    /// Whether `pid` is tracked under the start token it has now, after a fresh read, so that a
    /// child forked since the last sweep is still reached through its parent chain. `None` is a
    /// pid the table does not list.
    pub(crate) fn owns(self: &Arc<Self>, pid: i32) -> std::io::Result<Option<bool>> {
        let by_pid = self.snapshot()?;
        let state = self.lock();
        Ok(by_pid.get(&pid).map(|entry| state.tracked.get(&pid) == Some(&entry.token) && !state.claimed.contains(&pid)))
    }

    #[cfg(test)]
    pub(crate) fn tracked(&self) -> HashMap<i32, String> {
        self.lock().tracked.clone()
    }

    #[cfg(test)]
    pub(crate) fn edit(&self, edit: impl FnOnce(&mut HashMap<i32, String>)) {
        edit(&mut self.lock().tracked);
    }
}

fn merge_descendants(
    tracked: &mut HashMap<i32, String>,
    claimed: &mut HashSet<i32>,
    leader: i32,
    by_group: bool,
    by_pid: &HashMap<i32, Entry>,
    reused: impl Fn(i32, &str) -> bool,
) {
    let leader_reused = by_pid.get(&leader).is_some_and(|now| match tracked.get(&leader) {
        Some(token) => token != &now.token,
        None => {
            tracked.insert(leader, now.token.clone());
            false
        }
    });
    // Fixed point over parent chains and group membership.
    let mut added = true;
    while added {
        added = false;
        for entry in by_pid.values() {
            if tracked.contains_key(&entry.pid) || (leader_reused && (entry.pgid == leader || entry.ppid == leader)) {
                continue;
            }
            let in_group = by_group && entry.pgid == leader && leader > 1;
            let child = tracked.get(&entry.ppid).is_some_and(|token| !reused(entry.ppid, token));
            if in_group || child {
                if !in_group && claimed.contains(&entry.ppid) {
                    claimed.insert(entry.pid);
                }
                tracked.insert(entry.pid, entry.token.clone());
                added = true;
            }
        }
    }
}
