//! Real process trees and, where the machine has a systemd user manager, a real scope of this
//! test's own. Everything signalled was spawned here.

use std::{ffi::OsString, fs, sync::Arc, time::Duration};

use super::support::*;
use crate::monitor::Loop;
use crate::{default_allowlist, filter_env, process::Containment, reap, Options, ProcessHost, ReapOptions, Reason, StopProof, StopStatus};

/// FUG-588 and the peer check: a daemon whose parent exited stays owned, keeps the tree, and the
/// sweeps end with the last survivor.
#[tokio::test]
async fn a_daemon_forked_after_the_start_stays_owned() {
    let (host, _) = host_with(false);
    let daemon = "setsid sleep 1000 >/dev/null 2>&1 & echo \"DAEMON $!\"; exec sleep 1000";
    let script = format!("echo READY; read x; sh -c '{daemon}' & echo \"INTERMEDIATE $!\"; wait $!; echo REAPED; read y; exit 0");
    let proc = host.spawn(vendor(&script)).await.unwrap();
    let _leader = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    assert_eq!(line(&mut stdout).await, "READY");
    proc.write_line(b"fork").await.unwrap();
    let (mut intermediate, mut daemon) = (None, None);
    for _ in 0..2 {
        let text = line(&mut stdout).await;
        let (name, pid) = text.split_once(' ').unwrap();
        let owned = Some(Owned::new(pid.parse().unwrap()));
        match name {
            "DAEMON" => daemon = owned,
            _ => intermediate = owned,
        }
    }
    let (intermediate, daemon) = (intermediate.unwrap(), daemon.unwrap());
    let mut run = Loop::default();
    // setsid may not have run yet; the sweep that matters only needs the parent link.
    host.0.monitor.tick(&mut run, None);
    intermediate.kill();
    assert_eq!(line(&mut stdout).await, "REAPED");
    assert!(proc.owns_pid(daemon.pid).unwrap());
    assert!(!proc.owns_pid(i32::try_from(std::process::id()).unwrap()).unwrap());

    proc.close_stdin().await;
    drain(stdout);
    assert!(proc.wait().await.unwrap().success());
    host.0.monitor.tick(&mut run, None);
    assert!(!proc.tree_empty().unwrap());
    assert_eq!(host.0.monitor.members(), 1);

    // Killed before its setsid it would stay a zombie of the leader's group until reaped.
    let pid = rustix::process::Pid::from_raw(daemon.pid).unwrap();
    until(|| rustix::process::getpgid(Some(pid)) == Ok(pid)).await;
    daemon.kill();
    daemon.gone().await;
    until(|| {
        host.0.monitor.tick(&mut run, None);
        host.0.monitor.members() == 0
    })
    .await;
    assert!(proc.tree_empty().unwrap());
}

/// Ends the main thread of a child and starts a grandchild from another: the parent links of the
/// threads must still be followed.
const THREAD_EXIT: &str = r#"
import ctypes, platform, subprocess, threading, time
def late():
    while b") Z " not in open("/proc/self/stat", "rb").read():
        time.sleep(0.01)
    child = subprocess.Popen(["sleep", "1000"], start_new_session=True, stdout=subprocess.DEVNULL)
    print("GRANDCHILD", child.pid, flush=True)
    time.sleep(1000)
threading.Thread(target=late).start()
# SYS_exit ends the calling thread only.
ctypes.CDLL(None).syscall({"x86_64": 60, "aarch64": 93}[platform.machine()], 0)
"#;

#[tokio::test]
async fn descendants_of_a_process_without_its_main_thread_stay_owned() {
    let found = std::env::split_paths(&search_path()).any(|dir| dir.join("python3").is_file());
    if !found || !matches!(std::env::consts::ARCH, "x86_64" | "aarch64") {
        eprintln!("skipped: needs python3 on x86_64 or aarch64");
        return;
    }
    let mut options = vendor("setsid python3 -I -c \"$THREAD_EXIT\" & echo \"CHILD $!\"; exec sleep 1000");
    options.env.set("THREAD_EXIT", THREAD_EXIT);
    // The child without its main thread never runs a `SIGINT` handler.
    options.timeouts.sigint = Duration::from_millis(100);
    let proc = host().spawn(options).await.unwrap();
    let _leader = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    let child = Owned::new(pid_line(&mut stdout, "CHILD ").await);
    let grandchild = Owned::new(pid_line(&mut stdout, "GRANDCHILD ").await);
    let stat = fs::read_to_string(format!("/proc/{}/stat", child.pid)).unwrap();
    assert!(stat.contains(") Z "), "the child's main thread has not exited");
    assert!(proc.owns_pid(child.pid).unwrap());
    assert!(proc.owns_pid(grandchild.pid).unwrap());
    drain(stdout);
    stop(&proc).await;
    child.gone().await;
    grandchild.gone().await;
}

/// `None` where no systemd user scope can be made.
async fn scoped(host: &ProcessHost, name: &str) -> Option<(crate::Process, Owned)> {
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let mut options = Options {
        argv: ["/bin/sh", "-c", SLEEP].map(OsString::from).to_vec(),
        env: filter_env(std::env::vars_os(), default_allowlist(), [], []),
        xdg_runtime_dir: runtime_dir.clone(),
        session_id: format!("test-{name}-{}", std::process::id()),
        ..Options::default()
    };
    options.timeouts.sigint = Duration::from_secs(2);
    let mut env = options.env.clone();
    env.set("XDG_RUNTIME_DIR", runtime_dir);
    let paths = &options.paths;
    crate::launch::probe(host, paths.systemd_run(), paths.cgroup_root(), &env).await?;
    let proc = host.spawn(options).await.unwrap();
    let owned = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    assert_eq!(line(&mut stdout).await, "READY");
    drain(stdout);
    Some((proc, owned))
}

/// The kernel's own threaded cgroup, which no fake root can imitate, then the proof of a stop
/// and what a later start makes of the vanished scope.
#[tokio::test]
async fn a_real_scope_is_verified_stopped_and_proved() {
    let host = host();
    let Some((proc, _owned)) = scoped(&host, "threaded").await else {
        eprintln!("skipped: no systemd user scope on this machine");
        return;
    };
    let Containment::Scope(scope) = &proc.containment else { panic!("not contained: {:?}", proc.uncontained) };
    let threads = scope.dir.join("threads");
    fs::create_dir(&threads).unwrap();
    fs::write(threads.join("cgroup.type"), "threaded").unwrap();
    assert_eq!(scope.procs(), (vec![proc.pid()], None));
    assert!(proc.owns_pid(proc.pid()).unwrap());
    assert!(!proc.owns_pid(i32::try_from(std::process::id()).unwrap()).unwrap());
    assert!(!proc.tree_empty().unwrap());
    // systemd removes the scope once empty, the child cgroup first.
    fs::remove_dir(&threads).unwrap();
    let outcome = stop(&proc).await;
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Proved, reason: Reason::CgroupEmpty });
    let later = reap(proc.identity(), &ReapOptions::default()).await;
    assert!(later.tree_confirmed_gone(), "{later:?}");
}

/// A scope left by a host that went away is found by its unit and killed.
#[tokio::test]
async fn a_real_leftover_scope_is_reaped() {
    let host = host();
    let Some((proc, owned)) = scoped(&host, "leftover").await else {
        eprintln!("skipped: no systemd user scope on this machine");
        return;
    };
    let identity = proc.identity().clone();
    assert!(!identity.scope_unit.is_empty());
    let proc = Arc::new(proc);
    let outcome = reap(&identity, &ReapOptions::default()).await;
    assert_eq!(outcome.proof.status, StopStatus::Proved, "{outcome:?}");
    owned.gone().await;
    proc.wait().await.unwrap();
}
