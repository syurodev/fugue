//! What a security review found: each of these fails without its fix.

use std::ffi::OsString;
use std::fs;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;

use super::support::*;
use crate::launch::{probe, Expansion};
use crate::reap::reap_recorded;
use crate::signal::Sig;
use crate::spawn::look;
use crate::sweep::Sweeper;
use crate::table::{Entry, Table, TokenError};
use crate::{kind_of, reap, Identity, Kind, ProcessHost, ReapOptions, Reason, StopProof, StopStatus};

const BACKGROUND: &str = "sleep 1000 >/dev/null 2>&1 & echo \"CHILD $!\"; echo READY; read x; exit 0";

/// A vendor whose leader exits when asked, leaving a member of its group behind.
async fn leaves_a_group_member(options: crate::Options) -> (crate::Process, Owned, Owned) {
    let proc = host_with(false).0.spawn(options).await.unwrap();
    let leader = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    let child = Owned::new(pid_line(&mut stdout, "CHILD ").await);
    assert_eq!(line(&mut stdout).await, "READY");
    drain(stdout);
    proc.write_line(b"go").await.unwrap();
    proc.wait().await.unwrap();
    (proc, leader, child)
}

#[tokio::test]
async fn nothing_is_signalled_by_group_number_once_the_leader_is_reaped() {
    let roots = Roots::new();
    let (proc, _leader, child) = leaves_a_group_member(roots.vendor("sess-group", BACKGROUND, "")).await;
    mark_empty(&roots.scope_dir("fugue-vendor-sess-group.scope"));
    let outcome = stop(&proc).await;
    // The scope does not list the child, so for this tree it is not its own.
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Proved, reason: Reason::CgroupEmpty });
    assert!(child.alive());
}

/// The leader task's own signal, on a member that would answer: a killed one never does. A
/// scoped leader is reaped at its exit, so the group number is free from then on.
#[tokio::test]
async fn the_leader_task_signals_no_group_after_the_reap() {
    let dir = TempDir::new();
    let fifo = dir.0.join("fifo");
    let roots = Roots::new();
    let script = "mkfifo \"$FIFO\"; cat <\"$FIFO\" & echo \"CHILD $!\"; read x; exit 0";
    let mut options = roots.vendor("sess-fifo", script, "");
    options.env.set("FIFO", fifo.as_os_str());
    let proc = host_with(false).0.spawn(options).await.unwrap();
    let _leader = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    let _child = Owned::new(pid_line(&mut stdout, "CHILD ").await);
    // Returns once the member opened its end.
    let mut ping = fs::OpenOptions::new().write(true).open(&fifo).unwrap();
    proc.write_line(b"go").await.unwrap();
    proc.wait().await.unwrap();
    assert!(!unreaped(proc.pid()));
    proc.leader.signal(Sig::KILL).await;
    let _ = std::io::Write::write_all(&mut ping, b"ping\n");
    assert_eq!(line(&mut stdout).await, "ping");
    drop(ping);
    drain(stdout);
    mark_empty(&roots.scope_dir("fugue-vendor-sess-fifo.scope"));
    stop(&proc).await;
}

/// Whether `pid` is still a process, a zombie included.
fn unreaped(pid: i32) -> bool {
    rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid).unwrap()) != Err(rustix::io::Errno::SRCH)
}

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

/// A child that moves into its scope and ends between the two reads of one look.
#[test]
fn an_exit_between_the_reads_of_a_look_keeps_the_scope() {
    let happened = std::cell::Cell::new(false);
    // Whichever read comes first sees the time before; then the child moves and ends.
    let before = || !happened.replace(true);
    let first = look(|| (!before()).then_some(0), || (!before()).then_some("scope"));
    assert_eq!(first, Some(Ok("scope")));
}

#[tokio::test]
async fn a_stop_does_not_reach_the_next_run_of_the_same_unit() {
    let roots = Roots::new();
    let host = host();
    let (first, leader) = ready(&host, roots.vendor("sess-again", SLEEP, "")).await;
    leader.kill();
    first.wait().await.unwrap();
    // systemd removes the empty scope, and the next run makes the unit again.
    let dir = roots.scope_dir("fugue-vendor-sess-again.scope");
    fs::remove_dir_all(&dir).unwrap();
    let (second, owned) = ready(&host, roots.vendor("sess-again", SLEEP, "")).await;
    assert!(!first.owns_pid(second.pid()).unwrap());
    assert!(first.tree_empty().unwrap());
    let outcome = stop(&first).await;
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Proved, reason: Reason::CgroupEmpty });
    assert!(owned.alive());
    let emptied = dir.clone();
    let stopping = tokio::spawn(async move { stop(&second).await });
    owned.gone().await;
    mark_empty(&emptied);
    stopping.await.unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_gone_leader_is_told_apart_from_a_group_that_still_runs() {
    let (proc, _leader, child) = leaves_a_group_member(vendor(BACKGROUND)).await;
    let options = ReapOptions::default();
    let grouped = reap(proc.identity(), &options).await;
    assert_eq!(grouped.proof, StopProof { status: StopStatus::Unknown, reason: Reason::GroupNotEmpty });
    assert!(!grouped.leader_confirmed_gone && !grouped.tree_confirmed_gone());
    assert!(child.alive());
    child.kill();
    until(|| !crate::signal::group_has_members(proc.pid())).await;
    let gone = reap(proc.identity(), &options).await;
    assert_eq!(gone.proof, StopProof { status: StopStatus::Unknown, reason: Reason::LeaderGone });
    assert!(gone.leader_confirmed_gone && !gone.tree_confirmed_gone());
}

#[test]
fn a_start_before_that_of_pid_1_is_an_earlier_boot() {
    use crate::procstat::started_before;
    assert!(started_before("99.500", (100, 0)));
    assert!(started_before("100.4", (100, 5)));
    for token in ["100.5", "101.0", "0.0", "boot:5", "", "99"] {
        assert!(!started_before(token, (100, 5)), "{token}");
    }
}

fn given(roots: &Roots) -> Vec<String> {
    fs::read_to_string(roots.proc.join("args")).unwrap().lines().map(str::to_owned).collect()
}

/// The command as `systemd-run` is given it, and as the child then sees its argument.
#[tokio::test]
async fn systemd_run_is_not_let_expand_the_command() {
    for (old, argument) in [("", "$HOME ${X} $$"), ("expands", "$$HOME $${X} $$$$"), ("literal", "$HOME ${X} $$")] {
        let roots = Roots::new();
        let mut options = roots.vendor("sess-dollar", "", "");
        options.argv =
            ["sh", "-c", "printf '%s\\n' \"$1\"; echo READY; exec sleep 1000", "sh", "$HOME ${X} $$"].map(OsString::from).to_vec();
        options.env.set("FAKE_OLD_SYSTEMD", old);
        let proc = host().spawn(options).await.unwrap();
        let _leader = Owned::new(proc.pid());
        let mut stdout = proc.take_stdout().unwrap();
        assert_eq!(line(&mut stdout).await, "$HOME ${X} $$", "{old}");
        assert_eq!(line(&mut stdout).await, "READY");
        drain(stdout);
        let args = given(&roots);
        assert_eq!(args.last().unwrap(), argument, "{old}");
        assert_eq!(args.iter().any(|a| a == "--expand-environment=no"), old.is_empty());
        assert!(args.iter().any(|a| a == "--collect"));
        // The file that was checked is what runs, not a name to look up again.
        let program = &args[args.iter().position(|a| a == "--").unwrap() + 1];
        assert!(program.starts_with('/') && program.ends_with("/sh"), "{program}");
        mark_empty(&roots.scope_dir("fugue-vendor-sess-dollar.scope"));
        stop(&proc).await;
    }
}

#[tokio::test]
async fn a_failed_probe_is_asked_again() {
    let roots = Roots::new();
    let failing = roots.proc.join("fail");
    write(&failing, "");
    let mut env = env(&[("XDG_RUNTIME_DIR", "/run/user/1000")]);
    env.set("FAKE_FAIL", failing.as_os_str());
    let host = host();
    let paths = roots.paths();
    assert_eq!(probe(&host, paths.systemd_run(), paths.cgroup_root(), &env).await, None);
    fs::remove_file(&failing).unwrap();
    assert_eq!(probe(&host, paths.systemd_run(), paths.cgroup_root(), &env).await, Some(Expansion::Refused));
    write(&failing, "");
    assert_eq!(probe(&host, paths.systemd_run(), paths.cgroup_root(), &env).await, Some(Expansion::Refused));
}

#[tokio::test]
async fn a_command_that_ends_before_its_scope_is_seen_keeps_its_exit_code() {
    let roots = Roots::new();
    let elsewhere = "0::/elsewhere";
    let proc = host().spawn(roots.vendor("sess-quick", "exit 0", elsewhere)).await.unwrap();
    assert!(proc.wait().await.unwrap().success());
    assert_eq!(proc.identity().scope_unit, "");
    stop(&proc).await;
    let err = host().spawn(roots.vendor("sess-failing", "exit 3", elsewhere)).await.err().unwrap();
    assert_eq!(kind_of(&err), Some(Kind::StartFailed));
    assert!(err.to_string().contains("code 3"), "{err}");
}

#[tokio::test]
async fn a_spawn_that_fails_after_the_scope_was_verified_kills_it() {
    let roots = Roots::new();
    let kill = roots.scope_dir("fugue-vendor-sess-guard.scope").join("cgroup.kill");
    write(&kill, "0");
    let host = host();
    host.shutdown(Duration::from_secs(5)).await.unwrap();
    let mut options = roots.vendor("sess-guard", SLEEP, "");
    // Without the drain task the first one the host refuses is that of the wait.
    options.stderr_lines = true;
    assert!(host.spawn(options).await.is_err());
    assert_eq!(fs::read_to_string(kill).unwrap(), "1");
}

#[tokio::test(start_paused = true)]
async fn a_vendor_that_exits_during_the_interrupt_is_no_failed_interrupt() {
    let _hold = hold_clock();
    let mut options = vendor("echo READY; read x; exit 0");
    options.interrupt = Some(Arc::new(|stdin| {
        async move {
            stdin.write_line(b"interrupt").await?;
            futures::future::pending().await
        }
        .boxed()
    }));
    let (proc, _owned) = ready(&host(), options).await;
    let stopping = {
        let proc = Arc::clone(&proc);
        tokio::spawn(async move { stop(&proc).await })
    };
    proc.wait().await.unwrap();
    let outcome = drive(stopping).await;
    assert!(outcome.is_clean(), "{outcome:?}");
}

/// A zombie has its start token: the spawn of a command that already exited needs it.
#[cfg(target_os = "macos")]
#[test]
fn the_token_of_an_exited_child_is_read() {
    let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    while real_token(pid) != Err(crate::table::TokenError::NotLive) {
        std::thread::yield_now();
    }
    assert!(crate::macos::child_token(pid).is_some());
    child.wait().unwrap();
}
