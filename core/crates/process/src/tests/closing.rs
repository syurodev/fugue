//! What a host does to the processes nobody is left to stop.

#![allow(clippy::disallowed_methods)]

use std::io;
use std::os::unix::process::ExitStatusExt;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::process::{Child, Command};
use tokio::runtime::Handle;

use super::support::*;
use crate::ProcessHost;

/// Far past any step of these tests, so that a failure is an assertion and not a hang.
const DEADLINE: Duration = Duration::from_secs(30);

/// A drop cannot wait: the shutdown does.
#[tokio::test]
async fn closing_ends_the_drop_stops() {
    let host = host();
    let (proc, _owned) = ready(&host, vendor(IGNORE_ALL)).await;
    let pid = proc.pid();
    // The gate: a stop waits for the one before it.
    let gate = proc.stopping.lock().await;
    host.stop_detached(Arc::clone(&proc));
    let mut shutdown = std::pin::pin!(host.shutdown(DEADLINE));
    // On a paused clock this timer fires only once nothing else can run.
    tokio::time::pause();
    let early = tokio::time::timeout(Duration::from_secs(1), &mut shutdown).await;
    tokio::time::resume();
    assert!(early.is_err(), "the shutdown did not wait for the drop's stop");
    drop(gate);
    shutdown.await.unwrap();
    assert!(!unreaped(pid), "the shutdown returned before the drop's stop had ended");
}

#[tokio::test]
async fn kill_now_kills_the_group_with_no_stop() {
    let host = host();
    let (proc, _owned) = ready(&host, vendor(IGNORE_ALL)).await;
    host.kill_now();
    // Bounded: a process nothing killed would be waited for without end.
    let ended = tokio::time::timeout(DEADLINE, proc.wait()).await;
    assert_eq!(ended.unwrap().unwrap().signal, Some(rustix::process::Signal::KILL.as_raw()));
}

/// What a killed command is followed by, the second command of a probe for one, is not started.
#[tokio::test]
async fn nothing_starts_after_kill_now() {
    let host = host();
    host.kill_now();
    let refused = host.spawn(vendor("exit 0")).await.err().map(|error| error.code());
    assert_eq!(refused, Some(Code::Canceled));
    // Refused before the fork, not killed after it.
    let mut forked = false;
    let started = host.fork(|| {
        forked = true;
        sleeper().spawn()
    });
    assert!(started.is_err() && !forked);
}

fn sleeper() -> Command {
    let mut command = Command::new("/bin/sleep");
    command.arg("1000").process_group(0).kill_on_drop(true);
    command
}

#[tokio::test]
async fn a_forked_child_is_listed_at_once() {
    let host = host();
    let mut child = host.fork(|| sleeper().spawn()).unwrap();
    host.kill_now();
    let ended = tokio::time::timeout(DEADLINE, child.wait()).await.unwrap().unwrap();
    assert_eq!(ended.signal(), Some(rustix::process::Signal::KILL.as_raw()));
}

/// A fork that has made its child and has not come back, on a thread of its own.
struct HeldFork {
    child: Owned,
    release: Sender<()>,
    forking: JoinHandle<Result<Child, Error>>,
}

fn held_fork(host: &ProcessHost) -> HeldFork {
    let (forked, made) = channel();
    let (release, released) = channel::<()>();
    let (host, runtime) = (host.clone(), Handle::current());
    let forking = std::thread::spawn(move || {
        let _inside = runtime.enter();
        host.fork(|| {
            let child: io::Result<Child> = sleeper().spawn();
            forked.send(child.as_ref().unwrap().id().unwrap()).unwrap();
            // An error is a test that ended, which releases the fork too.
            let _ = released.recv();
            child
        })
    });
    let child = Owned::new(i32::try_from(made.recv_timeout(DEADLINE).unwrap()).unwrap());
    HeldFork { child, release, forking }
}

/// `kill_now` on a thread of its own, which is told when it returns.
fn killing(host: &ProcessHost) -> Receiver<()> {
    let (returned, told) = channel();
    let host = host.clone();
    std::thread::spawn(move || {
        host.kill_now();
        let _ = returned.send(());
    });
    told
}

#[tokio::test]
async fn kill_now_waits_for_the_fork_under_way() {
    let host = host();
    let held = held_fork(&host);
    let returned = killing(&host);
    // Far inside the second that kill_now gives a fork.
    assert!(returned.recv_timeout(Duration::from_millis(100)).is_err(), "kill_now went on past a fork under way");
    held.release.send(()).unwrap();
    returned.recv_timeout(DEADLINE).unwrap();
    held.child.gone().await;
}

#[tokio::test]
async fn a_held_up_fork_does_not_hold_kill_now() {
    let host = host();
    let held = held_fork(&host);
    assert!(killing(&host).recv_timeout(DEADLINE).is_ok(), "kill_now hangs on the fork");
    held.release.send(()).unwrap();
    // It kills what it made itself, and hands nothing out.
    let refused = held.forking.join().unwrap().err().map(|error| error.code());
    assert_eq!(refused, Some(Code::Canceled));
    held.child.gone().await;
}
