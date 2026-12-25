//! The kill of a host that ends without stopping: every tree it spawned, at once.

use super::support::*;
#[cfg(target_os = "linux")]
use crate::process::Containment;

/// A vendor that ignores every polite signal and has a child outside its group.
const STUBBORN: &str = "trap '' HUP INT TERM; setsid sleep 1000 & echo \"GRANDCHILD $!\"; echo READY; while :; do sleep 1; done";

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_kill_reaches_every_tree_also_one_nothing_holds_any_more() {
    let host = host();
    let mut trees = Vec::new();
    for keep in [true, false] {
        let process = host.spawn(vendor(STUBBORN)).await.unwrap();
        let leader = Owned::new(process.pid());
        let mut stdout = process.take_stdout().unwrap();
        let grandchild = Owned::new(pid_line(&mut stdout, "GRANDCHILD ").await);
        assert_eq!(line(&mut stdout).await, "READY");
        drain(stdout);
        // Dropping a process leaves its tree running.
        trees.push((leader, grandchild, keep.then_some(process)));
    }
    let killer = host.clone();
    std::thread::spawn(move || killer.kill_now()).join().unwrap();
    for (leader, grandchild, _) in &trees {
        leader.gone().await;
        grandchild.gone().await;
    }
    assert!(host.spawn(vendor(SLEEP)).await.is_err(), "nothing starts after the kill");
}

/// A spawn that is still verifying its containment has no handle anyone else holds.
#[tokio::test]
async fn a_kill_reaches_a_spawn_that_has_not_returned() {
    let host = host();
    let roots = Roots::new();
    // The launcher never moves the process into the scope, so the spawn is still verifying.
    let options = roots.vendor("killed", "exec sleep 1000", "0::/elsewhere");
    let pid_of = || {
        let entries = std::fs::read_dir(&roots.proc).unwrap();
        entries.filter_map(|entry| entry.unwrap().file_name().to_str()?.parse::<i32>().ok()).next()
    };
    let mut spawning = Box::pin(host.spawn(options));
    let pid = loop {
        tokio::select! {
            _ = &mut spawning => panic!("the spawn should still be verifying"),
            () = tokio::time::sleep(std::time::Duration::from_millis(10)) => {}
        }
        if let Some(pid) = pid_of() {
            break pid;
        }
    };
    let vendor = Owned::new(pid);
    assert!(vendor.alive());
    host.kill_now();
    // The spawn is not polled again: the process dies by the kill alone.
    vendor.gone().await;
    drop(spawning);
}

/// A member of a scope need not be anywhere near the leader's group: `cgroup.kill` reaches it.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_kill_writes_cgroup_kill_of_a_scope() {
    let (host, roots) = (host(), Roots::new());
    let (process, _owned) = ready(&host, roots.vendor("sess-killed", IGNORE_ALL, "")).await;
    let kill = roots.scope_dir("fugue-vendor-sess-killed.scope").join("cgroup.kill");
    write(&kill, "0");
    host.kill_now();
    assert_eq!(std::fs::read_to_string(&kill).unwrap(), "1");
    drop(process);
}

/// A spawn may be in its scope before the host has seen it there.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_kill_reaches_the_scope_of_a_spawn_that_has_not_seen_it_yet() {
    let (host, roots) = (host(), Roots::new());
    // The launcher reports another place, so the spawn keeps verifying.
    let mut spawning = Box::pin(host.spawn(roots.vendor("asked", "exec sleep 1000", "0::/elsewhere")));
    let pid = loop {
        tokio::select! {
            _ = &mut spawning => panic!("the spawn should still be verifying"),
            () = tokio::time::sleep(std::time::Duration::from_millis(10)) => {}
        }
        let entries = std::fs::read_dir(&roots.proc).unwrap();
        let mut pids = entries.filter_map(|entry| entry.unwrap().file_name().to_str()?.parse::<i32>().ok());
        if let Some(pid) = pids.next() {
            break pid;
        }
    };
    let vendor = Owned::new(pid);
    // The launcher has written all it writes; from here on the spawn is not polled.
    until(|| std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|name| name.trim() == "sleep")).await;
    let kill = roots.scope_dir("fugue-vendor-asked.scope").join("cgroup.kill");
    write(&kill, "0");
    roots.place(pid, "fugue-vendor-asked.scope");
    host.kill_now();
    assert_eq!(std::fs::read_to_string(&kill).unwrap(), "1");
    vendor.gone().await;
    drop(spawning);
}

/// Once its leader is gone a child that left the group is known only by what was recorded.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_kill_reaches_the_child_of_a_leader_that_ended() {
    let host = host();
    let script = "setsid sleep 1000 & echo \"GRANDCHILD $!\"; echo READY; read go";
    let process = host.spawn(vendor(script)).await.unwrap();
    let _leader = Owned::new(process.pid());
    let mut stdout = process.take_stdout().unwrap();
    let grandchild = Owned::new(pid_line(&mut stdout, "GRANDCHILD ").await);
    assert_eq!(line(&mut stdout).await, "READY");
    drain(stdout);
    let Containment::Tracked(tracker) = &process.containment else { panic!("in a scope") };
    // The record the sweep would make.
    tracker.snapshot().unwrap();
    process.close_stdin().await;
    process.wait().await.unwrap();
    assert!(grandchild.alive(), "the end of the leader must not end it by itself");
    // A later spawn must not forget the tree.
    let (later, _later) = ready(&host, vendor(ECHO)).await;
    host.kill_now();
    grandchild.gone().await;
    drop(later);
}

/// The death of the leader takes the link to a child that left its group, so the tree is read first.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_kill_records_the_tree_before_its_leader_dies() {
    let host = host();
    let script = "echo READY; read go; setsid sleep 1000 & echo \"GRANDCHILD $!\"; read end";
    let process = host.spawn(vendor(script)).await.unwrap();
    let _leader = Owned::new(process.pid());
    let mut stdout = process.take_stdout().unwrap();
    assert_eq!(line(&mut stdout).await, "READY");
    // No sweep from here on: only the kill can see the child that comes next.
    host.0.monitor.close();
    process.write_line(b"go\n").await.unwrap();
    let pid = pid_line(&mut stdout, "GRANDCHILD ").await;
    let grandchild = Owned::new(pid);
    let own_group = rustix::process::Pid::from_raw(pid).unwrap();
    until(|| rustix::process::getpgid(Some(own_group)) == Ok(own_group)).await;
    host.kill_now();
    grandchild.gone().await;
}
