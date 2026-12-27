//! What a kill does with a process whose environment does not tell it everything (FUG-680): one
//! that keeps starting programs, one that never gives all of it, and one the system refuses.

use std::io;

use fugue_process::ProcessHost;
use tokio_util::sync::CancellationToken;

use super::{adopting, child_of, detaching, detaching_of, running, until, Orphan};

/// Starts one program after another, and so is again and again between two of them, where it
/// reads as having no environment. Its environment is large, which makes the copying of it in,
/// where start and end of it are still the same, a long part of that.
const STARTING: &str =
    r#"/bin/sh -c 'i=0; while [ $i -lt 2000 ]; do export V$i=x; i=$((i+1)); done; exec /bin/sh -c "$0" "$0"' 'exec /bin/sh -c "$0" "$0"'"#;

/// Waits until the program of `STARTING` has its large environment, and so calls `exec` over and
/// over.
async fn starting(pid: i32) {
    let environ = format!("/proc/{pid}/environ");
    until("the programs to start", || std::fs::read(&environ).is_ok_and(|held| String::from_utf8_lossy(&held).contains("V1999="))).await;
}

#[tokio::test]
async fn one_of_the_hosts_own_that_keeps_starting_programs_outlives_an_exit() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = detaching_of(&host, STARTING, false).await;
    starting(orphan.pid).await;
    // Each kill goes on reading it for 20 ms at least: many reads find it between two programs.
    for _ in 0..20 {
        assert!(fugue_process::kill_adopted());
        assert!(running(orphan.pid), "killed for an environment that was not there to be read");
    }
    process.stop(&CancellationToken::new()).await;
}

#[tokio::test]
async fn a_vendors_that_keeps_starting_programs_ends_with_an_exit() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = detaching(&host, STARTING).await;
    starting(orphan.pid).await;
    assert!(fugue_process::kill_adopted());
    until("the orphan to die", || !running(orphan.pid)).await;
    process.stop(&CancellationToken::new()).await;
}

/// Takes a page in the middle of its environment from itself, so that no read gets all of it. As
/// many of these as the argument says, each the child of the one before, and a `sleep` under the
/// last.
const BLIND: &str = r#"env -i "A=$(printf %40000s)" python3 -c '
import ctypes, os, sys, time
for _ in range(int(sys.argv[1])):
    if os.fork():
        break
else:
    os.execv("/bin/sleep", ["sleep", "600"])
start = int(open("/proc/self/stat").read().rsplit(")", 1)[1].split()[47])
ctypes.CDLL(None).mprotect(ctypes.c_void_p((start // 4096 + 2) * 4096), 4096, 0)
time.sleep(600)
'"#;

/// What is under `orphan`, once each of the `count` that are to be blind is, and the `sleep`
/// under the last one runs.
async fn blinded(orphan: &Orphan, count: usize) -> Vec<Orphan> {
    let mut chain: Vec<Orphan> = Vec::new();
    for at in 0..count {
        let pid = chain.last().map_or(orphan.pid, |one| one.pid);
        chain.push(child_of(pid).await);
        let environ = format!("/proc/{pid}/environ");
        let cut = || std::fs::read(&environ).is_ok_and(|held| held.starts_with(b"A=") && held.len() < 40_000);
        until(&format!("number {at} to be blind"), cut).await;
    }
    let comm = format!("/proc/{}/comm", chain.last().unwrap().pid);
    until("the sleep", || std::fs::read_to_string(&comm).is_ok_and(|held| held == "sleep\n")).await;
    chain
}

/// What such a process leaves is handed to the host once it is killed: that has to be early
/// enough for the kill to go on to it.
async fn assert_an_exit_ends_all(host: &ProcessHost, count: usize) {
    let (process, _lines, orphan) = detaching(host, &format!("{BLIND} {count}")).await;
    let chain = blinded(&orphan, count).await;
    assert!(fugue_process::kill_adopted(), "it could not finish");
    until("all of them to die", || !running(orphan.pid) && chain.iter().all(|one| !running(one.pid))).await;
    process.stop(&CancellationToken::new()).await;
}

#[tokio::test]
async fn an_exit_kills_also_what_one_that_never_tells_leaves_behind() {
    let (_turn, host) = adopting().await;
    assert_an_exit_ends_all(&host, 1).await;
}

#[tokio::test]
async fn an_exit_kills_a_chain_of_processes_that_never_tell() {
    let (_turn, host) = adopting().await;
    assert_an_exit_ends_all(&host, 2).await;
}

/// Undumpable, as `ssh-agent` makes itself: the system refuses its environment, and with it what
/// would spare it. A vendor's process could do the same.
#[tokio::test]
async fn one_whose_environment_the_system_refuses_ends_with_an_exit() {
    // Root is refused nothing.
    if rustix::process::getuid().is_root() {
        return;
    }
    let (_turn, host) = adopting().await;
    let program = "python3 -c 'import ctypes, time; ctypes.CDLL(None).prctl(4, 0); time.sleep(600)'";
    let (process, _lines, orphan) = detaching_of(&host, program, false).await;
    let environ = format!("/proc/{}/environ", orphan.pid);
    let refused = || std::fs::read(&environ).is_err_and(|err| err.kind() == io::ErrorKind::PermissionDenied);
    until("its environment to be refused", refused).await;
    assert!(fugue_process::kill_adopted());
    until("the orphan to die", || !running(orphan.pid)).await;
    process.stop(&CancellationToken::new()).await;
}
