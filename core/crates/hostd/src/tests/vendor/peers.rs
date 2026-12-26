//! Which processes are refused as clients while sessions start and after they end.

use std::sync::atomic::Ordering;

use fugue_process::{Options, Reason, StopProof, StopStatus};
use tokio_util::sync::CancellationToken;

use super::*;

const PID: i32 = 4242;

fn starting(host: &Host) -> tokio::task::JoinHandle<Result<view::View, failure::Failed>> {
    let (service, target) = (Arc::clone(&host.service), host.target());
    tokio::spawn(async move { service.start_command("start-1", "claude", target).await })
}

fn unproved() -> StopProof {
    StopProof { status: StopStatus::Unknown, reason: Reason::GroupNotEmpty }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_waits_for_a_spawn_but_not_for_the_probe_before_it() {
    let host = Host::start().await;
    *host.vendor.pid.lock().unwrap() = PID;
    host.vendor.probe_gate.hold();
    host.vendor.spawn_gate.hold();
    host.vendor.start_gate.hold();
    let start = starting(&host);
    host.vendor.probe_gate.entered.notified().await;
    let checked = tokio::time::timeout(Duration::from_secs(2), host.service.owns_peer(PID)).await;
    assert!(matches!(checked, Ok(Ok(false))), "a probe must not hold a check");
    host.vendor.probe_gate.release();
    host.vendor.spawn_gate.entered.notified().await;
    let mut check = Box::pin(host.service.owns_peer(PID));
    assert!(futures::poll!(&mut check).is_pending(), "a spawn that has not registered holds a check");
    host.vendor.spawn_gate.release();
    assert!(check.await.unwrap());
    host.vendor.start_gate.release();
    start.await.unwrap().unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_cannot_be_installed_stays_refused_while_its_tree_is_not_empty() {
    let host = Host::start().await;
    *host.vendor.pid.lock().unwrap() = PID;
    *host.vendor.close_proof.lock().unwrap() = Some(unproved());
    host.vendor.start_gate.hold();
    let start = starting(&host);
    host.vendor.start_gate.entered.notified().await;
    host.service.close(Duration::from_secs(10)).await;
    host.vendor.start_gate.release();
    assert!(start.await.unwrap().is_err());
    assert_eq!(host.vendor.closes.load(Ordering::SeqCst), 1);
    assert!(host.service.owns_peer(PID).await.unwrap());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_session_stays_refused_until_its_tree_is_empty() {
    let host = Host::start().await;
    *host.vendor.pid.lock().unwrap() = PID;
    *host.vendor.close_proof.lock().unwrap() = Some(unproved());
    let session = host.session().await;
    assert!(host.service.close_command("close-1", &session).await.unwrap());
    assert!(host.service.owns_peer(PID).await.unwrap());
    host.stop().await;
}

/// A login, a check and the version probe before a start run outside every session.
#[tokio::test(flavor = "multi_thread")]
async fn a_child_of_a_process_outside_the_sessions_is_refused_all_the_same() {
    let host = Host::start().await;
    let path = [("PATH", std::env::var_os("PATH").unwrap_or_default())];
    let argv = ["/bin/sh", "-c", "sleep 100 & echo $!; read end"].map(Into::into).to_vec();
    let options = Options { argv, env: path.into_iter().collect(), ..Options::default() };
    let process = host.processes.spawn(options).await.unwrap();
    let child = process.take_stdout().unwrap().read_line().await.unwrap();
    let child: i32 = String::from_utf8(child).unwrap().trim().parse().unwrap();
    assert!(host.service.owns_peer(child).await.unwrap());
    assert!(!host.service.owns_peer(i32::try_from(std::process::id()).unwrap()).await.unwrap());
    process.stop(&CancellationToken::new()).await;
    host.stop().await;
}
