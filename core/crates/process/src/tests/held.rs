//! Uncontained leaders: held unreaped while their group lives, and reaped on every way out.

#![allow(clippy::disallowed_methods)]

use std::fs;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use super::support::*;
use crate::leader::{Leader, Unowned};
#[cfg(target_os = "linux")]
use crate::procfs::Procfs;
use crate::reap::reap_recorded;
use crate::signal::Sig;
use crate::sweep::Sweeper;
use crate::table::{Entry, Table, TokenError};
#[cfg(target_os = "linux")]
use crate::tracker::Tracker;
use crate::{reap, Identity, ProcessHost, ReapOptions, Reason, StopProof, StopStatus};

#[cfg(target_os = "linux")]
const BACKGROUND: &str = "sleep 1000 >/dev/null 2>&1 & echo \"CHILD $!\"; echo READY; read x; exit 0";

/// A vendor whose leader exits when asked, leaving a shell in its group that forks a child and
/// exits only when told to through the fifo, so that no read of the table sees the two together.
/// Returns the process, which holds its leader, and that late child.
async fn late_fork(host: &ProcessHost, dir: &TempDir) -> (crate::Process, Owned) {
    let fifo = dir.0.join("fifo");
    let shell = "read x <\"$FIFO\"; sleep 1000 & echo \"LATE $!\"";
    let script = format!("mkfifo \"$FIFO\"; sh -c '{shell}' & echo \"SHELL $!\"; read y; exit 0");
    let mut options = vendor(&script);
    options.env.set("FIFO", fifo.as_os_str());
    let proc = host.spawn(options).await.unwrap();
    let mut stdout = proc.take_stdout().unwrap();
    let shell = Owned::new(pid_line(&mut stdout, "SHELL ").await);
    let mut tell = fs::OpenOptions::new().write(true).open(&fifo).unwrap();
    proc.write_line(b"go").await.unwrap();
    assert!(proc.wait().await.unwrap().success());
    assert!(unreaped(proc.pid()), "held while its group has members");
    std::io::Write::write_all(&mut tell, b"fork\n").unwrap();
    let late = Owned::new(pid_line(&mut stdout, "LATE ").await);
    shell.gone().await;
    drain(stdout);
    (proc, late)
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_leftover_forked_between_two_sweeps_is_still_stopped() {
    let dir = TempDir::new();
    let (host, _) = host_with(false);
    let (proc, late) = late_fork(&host, &dir).await;
    let outcome = stop(&proc).await;
    assert_eq!(outcome.proof.reason, Reason::ScopeUnavailable, "{outcome:?}");
    late.gone().await;
    assert!(!unreaped(proc.pid()), "a stop reaps a leader nothing holds");
}

/// The leftover ends by itself and the stop has nothing to signal.
#[tokio::test]
async fn a_stop_reaps_a_leader_whose_group_emptied_by_itself() {
    let dir = TempDir::new();
    let (host, _) = host_with(false);
    let (proc, late) = late_fork(&host, &dir).await;
    late.kill();
    late.gone().await;
    stop(&proc).await;
    assert!(!unreaped(proc.pid()));
}

#[tokio::test]
async fn a_held_leader_is_reaped_at_shutdown_and_without_its_handle() {
    for shut in [true, false] {
        let dir = TempDir::new();
        let (host, _) = host_with(false);
        let (proc, late) = late_fork(&host, &dir).await;
        let pid = proc.pid();
        if shut {
            host.shutdown(Duration::from_secs(5)).await.unwrap();
            assert!(late.alive(), "a shutdown signals nothing");
        } else {
            drop(proc);
            assert!(unreaped(pid));
            late.kill();
        }
        until(|| !unreaped(pid)).await;
    }
}

/// A stop whose leader could not be ended still returns.
#[tokio::test]
async fn asking_to_reap_a_running_leader_does_not_wait_for_its_exit() {
    let (proc, _owned) = ready(&host(), vendor(SLEEP)).await;
    let asked = tokio::time::timeout(Duration::from_secs(20), proc.leader.release_if_empty()).await;
    assert!(asked.is_ok());
    assert!(proc.exit().is_none());
    stop(&proc).await;
}

/// A stranger that got the recorded pid and leads its own group does not block the session.
#[tokio::test]
async fn a_reused_pid_that_leads_a_group_is_not_the_recorded_group() {
    let (stranger, owned) = ready(&host(), vendor(SLEEP)).await;
    let mut recorded = stranger.identity().clone();
    recorded.start_token.push('1');
    let outcome = reap(&recorded, &ReapOptions::default()).await;
    assert_eq!(outcome.proof.reason, Reason::LeaderGone);
    assert!(outcome.leader_confirmed_gone);
    assert!(owned.alive());
    stop(&stranger).await;
}

/// The first read of the whole table fails.
struct FailsOnce(std::sync::atomic::AtomicBool);

impl Table for FailsOnce {
    fn id(&self) -> String {
        "fails-once".to_owned()
    }
    fn scan(&self) -> std::io::Result<Vec<Entry>> {
        if self.0.swap(false, Ordering::Relaxed) {
            return Err(std::io::Error::other("broken"));
        }
        Ok(Vec::new())
    }
    fn start_token(&self, _: i32) -> Result<String, TokenError> {
        Ok("token".to_owned())
    }
    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper> {
        unreachable!("a reap sweeps nothing")
    }
}

#[tokio::test]
async fn a_reap_signals_nothing_before_it_read_the_tree() {
    // Above `pid_max`: no signal can reach a process.
    let identity = Identity { pid: 1 << 30, start_token: "token".to_owned(), scope_unit: String::new() };
    let table = Arc::new(FailsOnce(true.into()));
    let outcome = reap_recorded(&identity, &ReapOptions::default(), table, false).await;
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Unknown, reason: Reason::ProcessUnreadable });
    assert!(!outcome.tree_confirmed_gone());
}

/// The leader's last act starts a server through a shell that exits at once: the two race the
/// first read of the group.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_leader_is_held_for_a_server_forked_while_the_group_is_read() {
    let (host, _) = host_with(false);
    for _ in 0..40 {
        // The sleep lets the host start watching before the leader ends.
        let script = "sleep 0.05; sh -c 'sleep 1000 >/dev/null 2>&1 & echo \"SERVER $!\"' & exit 0";
        let proc = host.spawn(vendor(script)).await.unwrap();
        // Waited for first: the group is read while the shell is still on its way.
        proc.wait().await.unwrap();
        let mut stdout = proc.take_stdout().unwrap();
        let server = Owned::new(pid_line(&mut stdout, "SERVER ").await);
        let held = unreaped(proc.pid());
        server.kill();
        server.gone().await;
        drain(stdout);
        stop(&proc).await;
        assert!(held, "reaped with a live member of its group");
    }
}

#[tokio::test]
async fn a_leader_that_something_else_reaped_is_not_waited_for_forever() {
    let (host, _) = host_with(false);
    let child = tokio::process::Command::new("/bin/sh").args(["-c", "exit 3"]).spawn().unwrap();
    let pid = i32::try_from(child.id().unwrap()).unwrap();
    rustix::process::waitpid(rustix::process::Pid::from_raw(pid), rustix::process::WaitOptions::empty()).unwrap();
    let released = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let before_reap = {
        let released = Arc::clone(&released);
        move || released.store(true, Ordering::Release)
    };
    let leader = Leader::start(&host.0.supervisor, pid, Unowned(Some(child)), || true, before_reap, |_| {}).unwrap();
    let exit = tokio::time::timeout(Duration::from_secs(20), leader.wait()).await;
    assert_eq!(exit.ok(), Some(Some(crate::Exit::default())));
    assert!(released.load(Ordering::Acquire));
    let signalled = leader.signal(Sig::KILL).await;
    assert!(signalled.group.is_ok() && signalled.leader.is_ok());
}

#[cfg(target_os = "linux")]
/// The real table, counting the reads of all of it.
struct Counted(Procfs, std::sync::atomic::AtomicUsize);

#[cfg(target_os = "linux")]
impl Table for Counted {
    fn id(&self) -> String {
        "counted".to_owned()
    }
    fn scan(&self) -> std::io::Result<Vec<Entry>> {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.scan()
    }
    fn start_token(&self, pid: i32) -> Result<String, TokenError> {
        self.0.start_token(pid)
    }
    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper> {
        unreachable!("nothing sweeps here")
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_tracked_member_answers_for_the_group_without_a_scan() {
    let proc = host_with(false).0.spawn(vendor(BACKGROUND)).await.unwrap();
    let _leader = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    let child = Owned::new(pid_line(&mut stdout, "CHILD ").await);
    drain(stdout);
    let table = Arc::new(Counted(Procfs::new("/proc"), 0.into()));
    let tracker = Tracker::new(proc.pid(), &proc.identity().start_token, table.clone(), false);
    let token = table.start_token(child.pid).unwrap();
    tracker.edit(|tracked| drop(tracked.insert(child.pid, token)));
    assert!(tracker.group_occupied());
    assert_eq!(table.1.load(Ordering::Relaxed), 0);
    child.kill();
    child.gone().await;
    assert!(!tracker.group_occupied());
    assert_eq!(table.1.load(Ordering::Relaxed), 1);
    stop(&proc).await;
}
