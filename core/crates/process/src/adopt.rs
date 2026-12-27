//! Adoption of orphans (FUG-655). A process whose parent ends is handed to the nearest ancestor
//! that asked for it, by default to init. A vendor's command can end its parent at once, so that
//! no read of the process table ever links it to the vendor. Once the host adopts, such a process
//! stays a descendant of the host for as long as the host runs: it is refused as a client, a forced
//! or clean exit kills it, and the host reaps it.
//!
//! Which session it came from is told by a mark in the environment it inherited. Linux only: the
//! other systems have no such setting that is sure.

/// The variable that carries the mark of one spawn.
pub(crate) const MARK: &str = "FUGUE_SPAWN_ID";

#[cfg(target_os = "linux")]
pub use linux::{adopt_orphans, kill_adopted, reap_adopted};
#[cfg(target_os = "linux")]
pub(crate) use linux::{descends, inherited, mark};
#[cfg(not(target_os = "linux"))]
pub use other::{adopt_orphans, kill_adopted, reap_adopted};
#[cfg(not(target_os = "linux"))]
pub(crate) use other::{descends, mark};

#[cfg(all(test, target_os = "linux"))]
use linux::climb;

#[cfg(not(target_os = "linux"))]
mod other {
    use std::io;

    /// Does nothing: see the limit in `docs/ports.md`.
    pub fn adopt_orphans() -> io::Result<()> {
        Ok(())
    }

    pub fn kill_adopted() {}

    pub fn reap_adopted() {}

    pub(crate) fn descends(_pid: i32) -> io::Result<bool> {
        Ok(false)
    }

    pub(crate) fn mark() -> Option<String> {
        None
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::{self, File};
    use std::io::{self, Read};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use fugue_platform::children::{self, stat, Own, Stat};
    use rustix::process::{getpid, set_child_subreaper, waitid, Pid, WaitId, WaitIdOptions};
    use tokio::signal::unix::{signal, SignalKind};

    use crate::signal::{signal_verified, Sig};

    static ADOPTING: AtomicBool = AtomicBool::new(false);

    /// How much of an environment is searched for a mark. One behind it is not found, and its
    /// process then belongs to no session.
    const MAX_ENVIRON: u64 = 4 << 20;
    /// Steps up a parent chain, and new starts of a chain that changed under the walk.
    const DEPTH: usize = 4096;
    const TRIES: usize = 16;
    /// How long a kill on the way out goes on: what a killed process leaves is adopted in turn.
    const KILL_WAIT: Duration = Duration::from_millis(500);
    /// How long a kill on the way out waits for a spawn under way.
    const SPAWN_WAIT: Duration = Duration::from_secs(1);

    fn me() -> i32 {
        getpid().as_raw_nonzero().get()
    }

    fn pids() -> impl Iterator<Item = i32> {
        let entries = fs::read_dir("/proc").into_iter().flatten().flatten();
        entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok()).filter(|pid| *pid > 1)
    }

    fn children_of(parent: i32) -> impl Iterator<Item = (i32, Stat)> {
        pids().filter_map(move |pid| stat(pid).ok().filter(|stat| stat.ppid == parent).map(|stat| (pid, stat)))
    }

    /// Makes this process the one that the orphans of its descendants are handed to, and reaps
    /// them, on a thread of its own, when the system says that a child ended. For the life of the
    /// process. Call it before anything is spawned; children that are there already are left alone.
    pub fn adopt_orphans() -> io::Result<()> {
        children::list(|own| children_of(me()).for_each(|(pid, stat)| own.add(pid, stat.start)));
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
                while ended.recv().await.is_some() {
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

    /// Reaps the adopted processes that ended. A listed child is left to whoever started it.
    pub fn reap_adopted() {
        // Looks without reaping: with no child ended there is nothing to search for.
        let look = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        let any = matches!(waitid(WaitId::All, look), Ok(Some(_)));
        // The search goes on beside the spawns; what it found is judged while none runs.
        let ended: Vec<i32> =
            if any { children_of(me()).filter(|(_, stat)| stat.zombie).map(|(pid, _)| pid).collect() } else { Vec::new() };
        children::while_no_spawn(None, |own| {
            for pid in ended {
                let orphan = stat(pid).is_ok_and(|now| now.ppid == me() && now.zombie && !own.holds(pid, now.start));
                // Not listed, and no spawn runs: nobody else waits for it.
                if let (true, Some(pid)) = (orphan, Pid::from_raw(pid)) {
                    let _ = waitid(WaitId::Pid(pid), WaitIdOptions::EXITED | WaitIdOptions::NOHANG);
                }
            }
            own.prune(|pid| stat(pid).ok().map(|stat| stat.start));
        });
    }

    fn cgroup(of: impl std::fmt::Display) -> Option<Vec<u8>> {
        fs::read(format!("/proc/{of}/cgroup")).ok()
    }

    /// Whether `pid` still is where the host is. One that was moved to a unit of its own, as a
    /// desktop does with what it launches, would not have been in a vendor's scope either.
    fn beside_host(pid: i32) -> bool {
        cgroup(pid) == cgroup("self")
    }

    /// The adopted processes that run: handed to the host, started by none of its own spawns, and
    /// beside it.
    fn adopted(own: &Own) -> Vec<(i32, u64)> {
        let adopted = children_of(me()).filter(|(pid, stat)| !stat.zombie && !own.holds(*pid, stat.start) && beside_host(*pid));
        adopted.map(|(pid, stat)| (pid, stat.start)).collect()
    }

    /// Kills every adopted process, and then what that leaves to the host, for a host that is
    /// about to exit. Nothing that is not a descendant of this process is signalled.
    pub fn kill_adopted() {
        if !ADOPTING.load(Ordering::Acquire) {
            return;
        }
        let deadline = Instant::now() + KILL_WAIT;
        loop {
            let left = children::while_no_spawn(Some(SPAWN_WAIT), |own| {
                let left = adopted(own);
                for &(pid, start) in &left {
                    let same = || stat(pid).is_ok_and(|now| now.start == start && now.ppid == me());
                    let _ = signal_verified(pid, Sig::KILL, same);
                }
                left.len()
            });
            if left.unwrap_or(0) == 0 || Instant::now() >= deadline {
                return;
            }
            std::thread::yield_now();
        }
    }

    /// The mark of one more spawn, `None` while nothing is adopted. No secret: it only tells the
    /// spawns of this boot apart.
    pub(crate) fn mark() -> Option<String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if !ADOPTING.load(Ordering::Acquire) {
            return None;
        }
        let start = stat(me()).map_or(0, |stat| stat.start);
        Some(format!("{}.{start}.{}", me(), NEXT.fetch_add(1, Ordering::Relaxed)))
    }

    /// Whether the environment at `file` holds `entry`, a `NAME=value`.
    fn holds_entry(file: &Path, entry: &[u8]) -> bool {
        let mut environ = Vec::new();
        let read = File::open(file).and_then(|file| file.take(MAX_ENVIRON).read_to_end(&mut environ));
        let held = read.is_ok() && environ.split(|byte| *byte == 0).any(|held| held == entry);
        // It may hold a token: no copy is kept past the search.
        environ.fill(0);
        held
    }

    /// Whether `pid`, whose parent is `ppid`, was handed to this host from the spawn marked
    /// `mark`: it inherited the mark, and it is still where the host is. `proc` is the root of the
    /// process table.
    pub(crate) fn inherited(proc: &Path, pid: i32, ppid: i32, mark: &str) -> bool {
        let of = proc.join(pid.to_string());
        let same_unit = || fs::read(of.join("cgroup")).ok() == fs::read(proc.join("self/cgroup")).ok();
        ppid == me() && same_unit() && holds_entry(&of.join("environ"), format!("{}={mark}", super::MARK).as_bytes())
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
