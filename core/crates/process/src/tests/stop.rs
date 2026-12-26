use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use futures::FutureExt;
use tokio_util::sync::CancellationToken;

use super::support::*;
use crate::{Options, Process, Reason, StopOutcome, StopProof, StopStatus};

/// What a stop of an uncontained tree that emptied records.
fn emptied() -> Reason {
    if cfg!(target_os = "linux") {
        Reason::ScopeUnavailable
    } else {
        Reason::GroupEmpty
    }
}

fn background(proc: &Arc<Process>) -> tokio::task::JoinHandle<StopOutcome> {
    let proc = Arc::clone(proc);
    tokio::spawn(async move { stop(&proc).await })
}

fn quiet_interrupt(options: &mut Options) {
    options.interrupt = Some(Arc::new(|_| async { Ok(()) }.boxed()));
}

#[tokio::test(start_paused = true)]
async fn the_protocol_interrupt_alone_ends_a_vendor_that_obeys_it() {
    let _hold = hold_clock();
    let mut options = vendor("echo READY; read x; exit 0");
    options.interrupt = Some(Arc::new(|stdin| async move { stdin.write_line(b"interrupt").await }.boxed()));
    let mut steps = record_steps(&mut options);
    let (proc, _owned) = ready(&host(), options).await;
    // The clock is held, so only the vendor's exit can end the step.
    let stopping = background(&proc);
    assert_eq!(steps.recv().await, Some("interrupt"));
    proc.wait().await.unwrap();
    let outcome = drive(stopping).await;
    assert!(outcome.is_clean());
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Unknown, reason: emptied() });
    assert!(steps.try_recv().is_err());
}

async fn escalation(script: &str, expected: &[&str]) {
    let _hold = hold_clock();
    let mut options = vendor(script);
    quiet_interrupt(&mut options);
    let mut steps = record_steps(&mut options);
    let (proc, owned) = ready(&host(), options).await;
    let stopping = background(&proc);
    assert_eq!(steps.recv().await, Some(expected[0]));
    for step in &expected[1..] {
        assert_eq!(advance_to_next(&mut steps).await, *step);
    }
    // The last step ends it; no time passes until it has.
    proc.wait().await.unwrap();
    let outcome = drive(stopping).await;
    assert!(outcome.is_clean(), "{outcome:?}");
    assert!(steps.try_recv().is_err());
    owned.gone().await;
}

#[tokio::test(start_paused = true)]
async fn escalates_to_sigint() {
    escalation(SLEEP, &["interrupt", "sigint"]).await;
}

#[tokio::test(start_paused = true)]
async fn escalates_to_sigterm() {
    escalation("trap '' INT; echo READY; exec sleep 1000", &["interrupt", "sigint", "sigterm"]).await;
}

#[tokio::test(start_paused = true)]
async fn escalates_to_sigkill() {
    escalation(IGNORE_ALL, &["interrupt", "sigint", "sigterm", "sigkill"]).await;
}

#[tokio::test(start_paused = true)]
async fn a_hanging_interrupt_does_not_hold_the_stop() {
    let _hold = hold_clock();
    let mut options = vendor(SLEEP);
    options.interrupt = Some(Arc::new(|_| futures::future::pending().boxed()));
    let mut steps = record_steps(&mut options);
    let (proc, _owned) = ready(&host(), options).await;
    let stopping = background(&proc);
    assert_eq!(advance_to_next(&mut steps).await, "interrupt");
    assert_eq!(advance_to_next(&mut steps).await, "sigint");
    proc.wait().await.unwrap();
    let outcome = drive(stopping).await;
    assert_eq!(outcome.interrupt_error.unwrap().code(), Code::DeadlineExceeded);
    assert_eq!(outcome.proof.reason, Reason::InterruptFailed);
}

#[tokio::test(start_paused = true)]
async fn a_failed_interrupt_is_returned_apart() {
    let _hold = hold_clock();
    let mut options = vendor(SLEEP);
    options.interrupt = Some(Arc::new(|_| async { Err(Error::new(Code::Unavailable, "no")) }.boxed()));
    let mut steps = record_steps(&mut options);
    let (proc, _owned) = ready(&host(), options).await;
    let stopping = background(&proc);
    assert_eq!(advance_to_next(&mut steps).await, "interrupt");
    assert_eq!(advance_to_next(&mut steps).await, "sigint");
    proc.wait().await.unwrap();
    let outcome = drive(stopping).await;
    assert_eq!(outcome.interrupt_error.unwrap().code(), Code::Unavailable);
    assert_eq!(outcome.proof.reason, Reason::InterruptFailed);
}

#[tokio::test]
async fn a_canceled_stop_kills_at_once() {
    let mut options = vendor(IGNORE_ALL);
    let mut steps = record_steps(&mut options);
    let (proc, owned) = ready(&host(), options).await;
    let canceled = CancellationToken::new();
    canceled.cancel();
    let outcome = proc.stop(&canceled).await;
    assert_eq!(outcome.proof.reason, Reason::ContextCanceled);
    // It is given only once the tree was seen empty.
    assert!(outcome.proof.tree_confirmed_gone());
    assert_eq!(steps.recv().await, Some("sigkill"));
    owned.gone().await;
}

#[tokio::test(start_paused = true)]
async fn group_members_are_killed_after_the_leader_exits() {
    let _hold = hold_clock();
    let mut options = vendor("sh -c 'trap \"\" INT TERM; echo \"CHILD $$\"; echo READY; exec sleep 1000' & wait");
    let mut steps = record_steps(&mut options);
    let proc = host().spawn(options).await.unwrap();
    let _leader = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    let child = Owned::new(pid_line(&mut stdout, "CHILD ").await);
    assert_eq!(line(&mut stdout).await, "READY");
    drain(stdout);
    let proc = Arc::new(proc);
    let stopping = background(&proc);
    assert_eq!(steps.recv().await, Some("sigint"));
    proc.wait().await.unwrap();
    assert!(child.alive());
    assert_eq!(advance_to_next(&mut steps).await, "sigterm");
    assert_eq!(advance_to_next(&mut steps).await, "sigkill");
    child.gone().await;
    let outcome = drive(stopping).await;
    assert_eq!(outcome.proof.reason, emptied());
}

/// A grandchild that left the group before any sweep could see it under a tracked parent, and
/// holds the pipes.
#[cfg(target_os = "linux")]
async fn escaped_holds_pipes(redirect: &str) {
    let _hold = hold_clock();
    let script = format!("read x; sh -c 'setsid sleep 1000 {redirect} & echo \"GRANDCHILD $!\"'; echo READY; exec sleep 1000");
    let mut options = vendor(&script);
    let mut steps = record_steps(&mut options);
    let (host, _) = host_with(false);
    let proc = host.spawn(options).await.unwrap();
    let _leader = Owned::new(proc.pid());
    proc.write_line(b"fork").await.unwrap();
    let mut stdout = proc.take_stdout().unwrap();
    let grandchild = Owned::new(pid_line(&mut stdout, "GRANDCHILD ").await);
    assert_eq!(line(&mut stdout).await, "READY");
    // Until its setsid it is in the leader's group, where the stop would reach it.
    let pid = rustix::process::Pid::from_raw(grandchild.pid);
    until(|| rustix::process::getpgid(pid).ok() == pid).await;
    let proc = Arc::new(proc);
    let stopping = background(&proc);
    assert_eq!(steps.recv().await, Some("sigint"));
    proc.wait().await.unwrap();
    let outcome = drive(stopping).await;
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Unknown, reason: Reason::PipeHeldOpen });
    assert!(!outcome.proof.tree_confirmed_gone());
    assert!(grandchild.alive(), "it is outside what the host tracked, so it is not signalled");
    // The pipes the first stop closed are not taken for their end.
    let again = drive(background(&proc)).await;
    assert_eq!(again.proof, outcome.proof);
    // The consumer's next read ends instead of hanging.
    assert!(stdout.read_line().await.is_err());
}

#[cfg(target_os = "linux")]
#[tokio::test(start_paused = true)]
async fn an_escaped_grandchild_holding_both_pipes_is_reported() {
    escaped_holds_pipes("").await;
}

#[cfg(target_os = "linux")]
#[tokio::test(start_paused = true)]
async fn an_escaped_grandchild_holding_stdout_is_reported() {
    escaped_holds_pipes("2>/dev/null").await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn stop_reaches_a_setsid_grandchild() {
    let (host, _) = host_with(true);
    let mut options = vendor("setsid sleep 1000 & echo \"GRANDCHILD $!\"; echo READY; exec sleep 1000");
    options.timeouts.sigint = Duration::from_millis(200);
    let proc = host.spawn(options).await.unwrap();
    let _leader = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    let grandchild = Owned::new(pid_line(&mut stdout, "GRANDCHILD ").await);
    assert_eq!(line(&mut stdout).await, "READY");
    own_group(grandchild.pid).await;
    drain(stdout);
    // The stop reads the table while the leader still holds the grandchild.
    let outcome = stop(&proc).await;
    assert_eq!(outcome.proof.status, StopStatus::Unknown);
    assert_eq!(outcome.proof.reason, emptied());
    grandchild.gone().await;
    assert_eq!(host.0.monitor.members(), 0);
    assert!(!host.0.monitor.is_running());
    host.shutdown(Duration::from_secs(5)).await.unwrap();
}

#[tokio::test]
async fn a_dropped_spawn_leaves_nothing_running() {
    let host = host();
    let roots = Roots::new();
    // The launcher never moves the process into the scope, so the spawn is still verifying.
    let options = roots.vendor("abandoned", "exec sleep 1000", "0::/elsewhere");
    let pid_of = || {
        let entries = std::fs::read_dir(&roots.proc).unwrap();
        entries.filter_map(|entry| entry.unwrap().file_name().to_str()?.parse::<i32>().ok()).next()
    };
    let mut spawning = Box::pin(host.spawn(options));
    let pid = loop {
        tokio::select! {
            _ = &mut spawning => panic!("the spawn should still be verifying"),
            () = tokio::time::sleep(Duration::from_millis(10)) => {}
        }
        if let Some(pid) = pid_of() {
            break pid;
        }
    };
    let vendor = Owned::new(pid);
    assert!(vendor.alive());
    drop(spawning);
    vendor.gone().await;
}
