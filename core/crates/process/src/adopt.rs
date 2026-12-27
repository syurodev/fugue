//! Adoption of orphans (FUG-655). A process whose parent ends is handed to the nearest ancestor
//! that asked for it, by default to init. A vendor's command can end its parent at once, so that
//! no read of the process table ever links it to the vendor. Once the host adopts, such a process
//! stays a descendant of the host for as long as the host runs: it is refused as a client, and the
//! host reaps it.
//!
//! Which session it came from is told by a mark in the environment it inherited. A forced or
//! clean exit kills what was adopted, except what carries the mark of the host's own commands
//! and no session's: a browser a login opened, say. Linux only: the other systems have no such
//! setting that is sure.

/// The variable that carries the mark of one spawn.
pub(crate) const MARK: &str = "FUGUE_SPAWN_ID";

#[cfg(target_os = "linux")]
pub use linux::{adopt_orphans, kill_adopted, reap_adopted};
#[cfg(target_os = "linux")]
pub(crate) use linux::{descends, inherited, kill_marked, mark, moved};
#[cfg(not(target_os = "linux"))]
pub use other::{adopt_orphans, kill_adopted, reap_adopted};
#[cfg(not(target_os = "linux"))]
pub(crate) use other::{descends, kill_marked, mark};

#[cfg(all(test, target_os = "linux"))]
use crate::environ::spared;
#[cfg(all(test, target_os = "linux"))]
use linux::{climb, listed_children, may_kill, Kill};

#[cfg(not(target_os = "linux"))]
mod other {
    use std::io;

    /// Does nothing: see the limit in `docs/ports.md`.
    pub fn adopt_orphans() -> io::Result<()> {
        Ok(())
    }

    pub fn kill_adopted() -> bool {
        true
    }

    pub fn reap_adopted() {}

    pub(crate) fn descends(_pid: i32) -> io::Result<bool> {
        Ok(false)
    }

    pub(crate) fn mark() -> Option<String> {
        None
    }

    #[allow(clippy::unused_async)]
    pub(crate) async fn kill_marked(_mark: &str) -> bool {
        true
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::io;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use fugue_platform::children::{self, ended, stat, Own, Stat};
    use rustix::process::{getpid, set_child_subreaper, waitid, Pid, WaitId, WaitIdOptions};
    use tokio::signal::unix::{signal, SignalKind};
    use tokio::sync::Notify;

    use crate::environ::{marked, spared};
    use crate::signal::{signal_verified, Sig};
    use crate::table::Claim;

    static ADOPTING: AtomicBool = AtomicBool::new(false);

    /// Steps up a parent chain, and new starts of a chain that changed under the walk.
    const DEPTH: usize = 4096;
    const TRIES: usize = 16;
    /// How long a kill on the way out goes on: what a killed process leaves is adopted in turn.
    const KILL_WAIT: Duration = Duration::from_millis(500);
    /// How long a kill on the way out waits for spawns under way.
    const SPAWN_WAIT: Duration = Duration::from_secs(1);
    /// Nothing to kill for this long, over more than one read, ends the kill: a process that
    /// hands itself on can be missed by a read.
    const SETTLE: Duration = Duration::from_millis(20);
    /// Between two reads of a stop.
    const PAUSE: Duration = Duration::from_millis(1);

    fn me() -> i32 {
        getpid().as_raw_nonzero().get()
    }

    fn pids() -> impl Iterator<Item = i32> {
        let entries = fs::read_dir("/proc").into_iter().flatten().flatten();
        entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok()).filter(|pid| *pid > 1)
    }

    fn children_among(parent: i32, pids: impl Iterator<Item = i32>) -> impl Iterator<Item = (i32, Stat)> {
        pids.filter_map(move |pid| stat(pid).ok().filter(|stat| stat.ppid == parent).map(|stat| (pid, stat)))
    }

    /// The children of this process as the kernel lists them under `proc`, `None` where it keeps
    /// no such list.
    pub(crate) fn listed_children(proc: &Path) -> Option<Vec<i32>> {
        let mut pids = Vec::new();
        for task in fs::read_dir(proc.join("self/task")).ok()?.flatten() {
            match fs::read_to_string(task.path().join("children")) {
                Ok(listed) => pids.extend(listed.split_ascii_whitespace().filter_map(|pid| pid.parse::<i32>().ok())),
                // A thread that ended meanwhile.
                Err(_) if !task.path().exists() => {}
                Err(_) => return None,
            }
        }
        Some(pids)
    }

    /// Makes this process the one that the orphans of its descendants are handed to, and reaps
    /// them, on a thread of its own, when the system says that a child ended. For the life of the
    /// process. Call it before anything is spawned; children that are there already are left alone.
    pub fn adopt_orphans() -> io::Result<()> {
        let spawned = Arc::new(Notify::new());
        let idle = Arc::clone(&spawned);
        let existing = |own: &mut Own| children_among(me(), pids()).for_each(|(pid, stat)| own.add(pid, stat.start));
        children::list(this_host(), move || idle.notify_one(), existing);
        let (ready, listening) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new().name("reap".to_owned()).spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime,
                Err(err) => {
                    let _ = ready.send(Err(err));
                    return;
                }
            };
            runtime.block_on(async move {
                let mut ended = match signal(SignalKind::child()) {
                    Ok(ended) => ended,
                    Err(err) => {
                        let _ = ready.send(Err(err));
                        return;
                    }
                };
                let _ = ready.send(Ok(()));
                loop {
                    // A turn skipped for a spawn under way is taken once that is done.
                    tokio::select! {
                        told = ended.recv() => if told.is_none() { return },
                        () = spawned.notified() => {}
                    }
                    reap_adopted();
                }
            });
        })?;
        listening.recv().map_err(io::Error::other)??;
        // Last: nothing is adopted that nobody reaps.
        set_child_subreaper(Some(getpid()))?;
        ADOPTING.store(true, Ordering::Release);
        Ok(())
    }

    /// Reaps the adopted processes that ended. A listed child is left to whoever started it, and
    /// while a spawn is under way nothing is reaped.
    pub fn reap_adopted() {
        // Looks without reaping: with no child ended there is nothing to search for.
        let look = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        if !matches!(waitid(WaitId::All, look), Ok(Some(_))) {
            return;
        }
        // The search goes on beside the spawns; what it found is judged while none runs.
        let listed = listed_children(Path::new("/proc"));
        let mine: Box<dyn Iterator<Item = i32>> = match listed {
            Some(listed) => Box::new(listed.into_iter()),
            None => Box::new(pids()),
        };
        let zombies: Vec<i32> = children_among(me(), mine).filter(|(_, stat)| stat.zombie).map(|(pid, _)| pid).collect();
        children::between_spawns(Duration::ZERO, |own| {
            for pid in zombies {
                let orphan = stat(pid).is_ok_and(|now| now.ppid == me() && now.zombie && !own.holds(pid, now.start));
                // Not listed, and no spawn runs: nobody else waits for it.
                if let (true, Some(pid)) = (orphan, Pid::from_raw(pid)) {
                    let _ = waitid(WaitId::Pid(pid), WaitIdOptions::EXITED | WaitIdOptions::NOHANG);
                }
            }
            own.prune(|pid| stat(pid).map(|stat| stat.start));
        });
    }

    /// Whether the two cgroup files were read and say the same.
    fn same_unit(one: &Path, other: &Path) -> bool {
        matches!((fs::read(one), fs::read(other)), (Ok(one), Ok(other)) if one == other)
    }

    /// Whether `pid` is known to have left the unit of this process: both were read and differ.
    /// `proc` is the root of the process table.
    pub(crate) fn moved(proc: &Path, pid: i32) -> bool {
        let of = proc.join(pid.to_string()).join("cgroup");
        matches!((fs::read(of), fs::read(proc.join("self/cgroup"))), (Ok(one), Ok(other)) if one != other)
    }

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
    }

    impl Kill {
        fn new() -> Self {
            let now = Instant::now();
            Self { deadline: now + KILL_WAIT, since: now, quiet: 0, seen: None }
        }

        /// One read. `Some` ends the kill: `false` if some are still there at [`KILL_WAIT`].
        pub(crate) fn round(&mut self, own: &Own, picks: &impl Fn(&Path) -> bool) -> Option<bool> {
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
                } else if beside_host(pid) && picks(Path::new(&format!("/proc/{pid}"))) {
                    let _ = signal_verified(pid, Sig::KILL, || may_kill(stat(pid), now.start, beside_host(pid)));
                    (active, found) = (true, true);
                } else if ended(Path::new("/proc"), pid) {
                    active = true;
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
            (Instant::now() >= self.deadline).then(|| self.seen.is_none_or(|at| at.elapsed() >= SETTLE))
        }
    }

    /// Kills what was left to the host, for a host that is about to exit. What the host's own
    /// commands left is spared. `false`: it could not finish. No runtime is needed.
    pub fn kill_adopted() -> bool {
        if !ADOPTING.load(Ordering::Acquire) {
            return true;
        }
        let host = this_host();
        let picks = |of: &Path| !spared(of, &host);
        let mut kill = Kill::new();
        loop {
            match children::between_spawns(SPAWN_WAIT, |own| kill.round(own, &picks)) {
                None => return false,
                Some(Some(done)) => return done,
                Some(None) => std::thread::yield_now(),
            }
        }
    }

    /// Kills the orphans that carry the mark of one tree. Asked at its stop beside the reads of
    /// the table, which never find a process that hands itself on fast enough. No spawn is waited
    /// for: no child being started can carry the mark of a tree that is being stopped.
    pub(crate) async fn kill_marked(mark: &str) -> bool {
        let entry = format!("{}={mark}", super::MARK);
        let picks = |of: &Path| marked(of, &entry);
        let mut kill = Kill::new();
        loop {
            // Nothing listed: nothing is adopted.
            match children::listed_now(|own| kill.round(own, &picks)) {
                None => return true,
                Some(Some(done)) => return done,
                Some(None) => tokio::time::sleep(PAUSE).await,
            }
        }
    }

    /// What every mark of this host starts with: which process the host is.
    fn this_host() -> String {
        format!("{}.{}.", me(), stat(me()).map_or(0, |stat| stat.start))
    }

    /// The mark of one more vendor's run, `None` while nothing is adopted. No secret: it only
    /// tells the spawns of this boot apart.
    pub(crate) fn mark() -> Option<String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        ADOPTING.load(Ordering::Acquire).then(|| format!("{}{}", this_host(), NEXT.fetch_add(1, Ordering::Relaxed)))
    }

    /// Whether `pid`, whose parent is `ppid`, was handed to this host from the spawn marked
    /// `mark`: it inherited the mark, and it is still where the host is. `proc` is the root of the
    /// process table.
    pub(crate) fn inherited(proc: &Path, pid: i32, ppid: i32, mark: &str) -> Claim {
        if ppid != me() {
            return Claim::Other;
        }
        let of = proc.join(pid.to_string());
        let entry = format!("{}={mark}", super::MARK);
        match same_unit(&of.join("cgroup"), &proc.join("self/cgroup")) && marked(&of, &entry) {
            true => Claim::Mine,
            // Asked after the reads: one that ended meanwhile may have handed itself on.
            false if ended(proc, pid) => Claim::Gone,
            false => Claim::Other,
        }
    }

    /// Whether `pid` descends from this process, which adopts: then it was started by the host or
    /// by something the host started, a vendor's detached process included. The host itself does
    /// not. An error is a chain that could not be read, and the caller refuses.
    pub(crate) fn descends(pid: i32) -> io::Result<bool> {
        if !ADOPTING.load(Ordering::Acquire) {
            return Ok(false);
        }
        climb(pid, me(), stat)
    }

    /// Follows the parents of `pid` to `host` or to the top.
    pub(crate) fn climb(pid: i32, host: i32, stat: impl Fn(i32) -> io::Result<Stat>) -> io::Result<bool> {
        let mut broke = None;
        'again: for _ in 0..TRIES {
            let (mut child, mut of) = (pid, stat(pid)?);
            for _ in 0..DEPTH {
                let parent = of.ppid;
                if parent == host {
                    return Ok(true);
                }
                if parent <= 1 {
                    return Ok(false);
                }
                match stat(parent) {
                    // A parent is not younger than its child: that would be another process.
                    Ok(next) if next.start <= of.start => (child, of) = (parent, next),
                    Ok(_) => continue 'again,
                    Err(err) if matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied) => {
                        // A parent that ended has its child handed on before it can be missed. One
                        // that stays named and unseen is another user's, hidden by the mount.
                        if broke == Some((child, parent)) {
                            return Ok(false);
                        }
                        broke = Some((child, parent));
                        continue 'again;
                    }
                    Err(err) => return Err(err),
                }
            }
            break;
        }
        Err(io::Error::other("the parents of a process did not hold still"))
    }
}

#[cfg(test)]
#[cfg(target_os = "linux")]
#[path = "tests/adopt.rs"]
mod tests;
