//! What a host does to the processes nobody is left to stop.

use std::time::Duration;

use super::support::*;

/// A drop cannot wait: the shutdown does, and kills what ignores the graceful steps, which alone
/// would outlast its deadline.
#[tokio::test]
async fn closing_ends_the_drop_stops() {
    let host = host();
    let (proc, _owned) = ready(&host, vendor(IGNORE_ALL)).await;
    let pid = proc.pid();
    host.stop_detached(proc);
    host.shutdown(Duration::from_secs(5)).await.unwrap();
    assert!(!unreaped(pid), "the shutdown returned before the drop's stop had ended");
}

#[tokio::test]
async fn kill_now_kills_the_group_with_no_stop() {
    let host = host();
    let (proc, _owned) = ready(&host, vendor(IGNORE_ALL)).await;
    host.kill_now();
    // Bounded: a process nothing killed would be waited for without end.
    let ended = tokio::time::timeout(Duration::from_secs(30), proc.wait()).await;
    assert_eq!(ended.unwrap().unwrap().signal, Some(rustix::process::Signal::KILL.as_raw()));
}
