use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use rustix::io::Errno;

use super::support::*;
use crate::process::Containment;
use crate::spawn::Limits;
use crate::{kind_of, Identity, Kind, Options, Process, Reason, StopOutcome, StopProof, StopStatus};

const UNPLACED: i32 = 4242;

fn proved(reason: Reason) -> StopProof {
    StopProof { status: StopStatus::Proved, reason }
}

/// Stops a contained vendor and calls `emptied` once its leader and output ended, while the
/// stop still waits for the scope.
async fn stop_and_empty(proc: Arc<Process>, emptied: impl FnOnce()) -> StopOutcome {
    let stopping = {
        let proc = Arc::clone(&proc);
        tokio::spawn(async move { stop(&proc).await })
    };
    proc.wait().await.unwrap();
    emptied();
    stopping.await.unwrap()
}

#[tokio::test]
async fn a_verified_scope_that_empties_is_proved() {
    for removed in [false, true] {
        let roots = Roots::new();
        let mut options = roots.vendor("sess-proved", SLEEP, "");
        options.memory_max = "2G".to_owned();
        options.cpu_weight = 100;
        let (proc, _owned) = ready(&host(), options).await;
        let unit = "fugue-vendor-sess-proved.scope";
        let want = Identity { pid: proc.pid(), start_token: format!("{BOOT}:98765"), scope_unit: unit.to_owned() };
        assert_eq!(proc.identity(), &want);
        assert!(!proc.tree_empty().unwrap());
        let dir = roots.scope_dir(unit);
        let outcome = stop_and_empty(proc, || {
            if removed {
                fs::remove_dir_all(&dir).unwrap();
            } else {
                mark_empty(&dir);
            }
        })
        .await;
        assert_eq!(outcome.proof, proved(Reason::CgroupEmpty));
        assert!(outcome.is_clean());
    }
}

#[tokio::test]
async fn an_unverified_scope_is_not_recorded_or_proved() {
    let roots = Roots::new();
    let options = roots.vendor("sess-unverified", SLEEP, "0::/user.slice/wrong-unit.scope");
    let (proc, _owned) = ready(&host_without_scope(), options).await;
    assert_eq!(proc.identity().scope_unit, "");
    let outcome = stop(&proc).await;
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Unknown, reason: Reason::ScopeUnverified });
}

/// The scope the launcher asked for holds what the table may never show, so a stop kills it,
/// confirmed in time or not.
#[tokio::test]
async fn a_scope_that_is_confirmed_late_is_killed_at_the_stop() {
    let roots = Roots::new();
    let options = roots.vendor("sess-late", SLEEP, "0::/user.slice/wrong-unit.scope");
    let (proc, _owned) = ready(&host_without_scope(), options).await;
    assert!(matches!(proc.containment, Containment::Tracked(_)));
    let unit = "fugue-vendor-sess-late.scope";
    let kill = roots.scope_dir(unit).join("cgroup.kill");
    write(&kill, "0");
    roots.place(proc.pid(), unit);
    let Containment::Tracked(tracker) = &proc.containment else { panic!("not tracked") };
    tracker.snapshot().unwrap();
    // The leader's pid no longer tells the scope, as once a vendor ended by itself.
    roots.place(proc.pid(), "session.slice/other.scope");
    stop(&proc).await;
    assert_eq!(fs::read_to_string(kill).unwrap(), "1");
}

#[tokio::test]
async fn a_failed_probe_falls_back_to_the_tracker() {
    let roots = Roots::new();
    fs::remove_file(roots.cgroup.join("cgroup.controllers")).unwrap();
    let stat = "mkdir -p \"$P/$$\"; printf '%s (v) S 1 %s %s 0 0 0 0 0 0 0 0 0 0 0 20 0 1 0 7 0\\n' $$ $$ $$ >\"$P/$$/stat\"";
    let mut options = roots.vendor("sess-fallback", &format!("{stat}; {SLEEP}"), "");
    options.env.set("P", roots.proc.as_os_str());
    let (proc, _owned) = ready(&host(), options).await;
    assert!(matches!(proc.containment, Containment::Tracked(_)));
    assert_eq!(proc.identity().scope_unit, "");
    assert_eq!(proc.identity().start_token, format!("{BOOT}:7"));
    let outcome = stop(&proc).await;
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Unknown, reason: Reason::ScopeUnavailable });
}

#[tokio::test]
async fn containment_fails_closed() {
    let roots = Roots::new();
    let err = host().spawn(roots.vendor("  ", SLEEP, "")).await.err().unwrap();
    assert_eq!(err.code(), Code::InvalidArgument);
    // No start token can be read: the spawn fails and the child is killed.
    let mut options = vendor(SLEEP);
    options.paths = roots.paths();
    let (mut host, events) = host_with(true);
    let short = Duration::from_millis(200);
    set_limits(&mut host, Limits { token: short, scope: short, ..Limits::default() });
    let err = host.spawn(options).await.err().unwrap();
    assert_eq!(kind_of(&err), Some(Kind::StartFailed));
    let spawned = events.lock().unwrap().iter().find_map(|event| match event {
        crate::Event::Spawned { pid, .. } => Some(*pid),
        _ => None,
    });
    assert_eq!(rustix::process::test_kill_process(rustix::process::Pid::from_raw(spawned.unwrap()).unwrap()), Err(Errno::SRCH));
}

/// A contained vendor only `SIGKILL` ends, whose fake scope also lists `members`.
async fn stubborn(roots: &Roots, session: &str, members: &[i32]) -> (Arc<Process>, Owned, std::path::PathBuf) {
    let mut options: Options = roots.vendor(session, IGNORE_ALL, "");
    options.timeouts.sigint = Duration::from_millis(50);
    options.timeouts.sigterm = Duration::from_millis(50);
    options.timeouts.sigkill = Duration::from_millis(500);
    let (proc, owned) = ready(&host(), options).await;
    let dir = roots.scope_dir(&format!("fugue-vendor-{session}.scope"));
    let listed: String = std::iter::once(&proc.pid()).chain(members).map(|pid| format!("{pid}\n")).collect();
    write(&dir.join("cgroup.procs"), &listed);
    (proc, owned, dir)
}

/// Replaces the signal to scope members, so that the made-up pid never reaches the kernel.
fn refuse(proc: &Process) -> Arc<AtomicU32> {
    let refused = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&refused);
    let Containment::Scope(scope) = &proc.containment else { panic!("not contained") };
    let _ = scope.signaller.set(Box::new(move |pid, _| {
        assert_eq!(pid, UNPLACED);
        count.fetch_add(1, Ordering::Relaxed);
        Err(Errno::PERM)
    }));
    refused
}

#[tokio::test]
async fn cgroup_kill_is_preferred_and_a_refused_member_does_not_stop_it() {
    let roots = Roots::new();
    let (proc, _owned, dir) = stubborn(&roots, "sess-cgkill", &[UNPLACED]).await;
    write(&dir.join("cgroup.kill"), "0");
    let refused = refuse(&proc);
    let empty = dir.clone();
    let outcome = stop_and_empty(proc, move || mark_empty(&empty)).await;
    assert_eq!(outcome.proof, proved(Reason::CgroupEmpty));
    assert!(outcome.is_clean());
    assert_eq!(fs::read_to_string(dir.join("cgroup.kill")).unwrap(), "1");
    assert_eq!(refused.load(Ordering::Relaxed), 2, "SIGINT and SIGTERM only");
}

#[tokio::test]
async fn an_unsignalable_survivor_is_not_proved_gone() {
    let roots = Roots::new();
    let (proc, _owned, _dir) = stubborn(&roots, "sess-eperm", &[UNPLACED]).await;
    let refused = refuse(&proc);
    let outcome = stop(&proc).await;
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Unknown, reason: Reason::KillFailed });
    assert_eq!(outcome.kill_error.unwrap().code(), Code::Internal);
    assert_eq!(refused.load(Ordering::Relaxed), 3);
}

#[tokio::test]
async fn a_refused_sigkill_on_a_tree_that_empties_is_proved() {
    let roots = Roots::new();
    let (proc, _owned, dir) = stubborn(&roots, "sess-empties", &[UNPLACED]).await;
    let refused = refuse(&proc);
    let outcome = stop_and_empty(proc, move || mark_empty(&dir)).await;
    assert_eq!(outcome.proof, proved(Reason::CgroupEmpty));
    assert!(outcome.is_clean());
    assert_eq!(refused.load(Ordering::Relaxed), 3);
}

/// A pid listed in the scope that the kernel places elsewhere is another process by now: it is
/// not signalled.
#[tokio::test]
async fn a_listed_pid_outside_the_scope_is_not_signalled() {
    let roots = Roots::new();
    let (bystander, bystander_owned) = ready(&host(), vendor(SLEEP)).await;
    roots.place(bystander.pid(), "session.slice/other.scope");
    let (proc, _owned, dir) = stubborn(&roots, "sess-reused", &[bystander.pid()]).await;
    let outcome = stop_and_empty(proc, move || mark_empty(&dir)).await;
    assert_eq!(outcome.proof, proved(Reason::CgroupEmpty));
    assert!(bystander_owned.alive());
    stop(&bystander).await;
}

#[tokio::test]
async fn an_oversized_tree_is_still_killed() {
    let roots = Roots::new();
    let (proc, _owned, dir) = stubborn(&roots, "sess-overfull", &[]).await;
    for child in 0..=crate::cgroup_walk::MAX_SCOPE_CGROUPS {
        fs::create_dir(dir.join(format!("c{child}"))).unwrap();
    }
    let outcome = stop_and_empty(proc, move || mark_empty(&dir)).await;
    assert_eq!(outcome.proof.status, StopStatus::Proved);
}

#[tokio::test]
async fn nested_cgroups_are_owned_counted_and_listed() {
    let roots = Roots::new();
    let (proc, _owned) = ready(&host(), roots.vendor("sess-nested", SLEEP, "")).await;
    let unit = "fugue-vendor-sess-nested.scope";
    let dir = roots.scope_dir(unit);
    write(&dir.join("cgroup.procs"), "");
    write(&dir.join("nested/cgroup.procs"), &format!("{UNPLACED}\n"));
    roots.place(UNPLACED, &format!("{unit}/nested"));
    roots.place(UNPLACED + 1, &format!("{unit}-other"));
    assert!(proc.owns_pid(UNPLACED).unwrap());
    assert!(!proc.owns_pid(UNPLACED + 1).unwrap());
    assert_eq!(kind_of(&proc.owns_pid(UNPLACED + 2).unwrap_err()), Some(Kind::IdentityMismatch));
    assert_eq!(kind_of(&proc.owns_pid(0).unwrap_err()), Some(Kind::IdentityMismatch));
    assert!(!proc.tree_empty().unwrap());
    // Without cgroup.events the members decide, the nested ones included.
    fs::remove_file(dir.join("cgroup.events")).unwrap();
    assert!(!proc.tree_empty().unwrap());
    let Containment::Scope(scope) = &proc.containment else { panic!("not contained") };
    assert_eq!(scope.procs(), (vec![UNPLACED], None));
    fs::remove_dir_all(&dir).unwrap();
    assert!(proc.tree_empty().unwrap());
    stop(&proc).await;
}

/// The respawn of a session targets its scope unit. While the old scope has processes the
/// launcher refuses it: the spawn fails, and what runs there is not touched.
#[tokio::test]
async fn a_respawn_fails_closed_while_the_old_scope_has_processes() {
    let roots = Roots::new();
    let host = host();
    let options = || {
        let mut options = roots.vendor("respawn", SLEEP, "");
        options.env.set("FAKE_REFUSE_EXISTING_UNIT", "1");
        options
    };
    let (first, owned) = ready(&host, options()).await;
    // The refused launcher shows no process, so the spawn ends when its limit does.
    let mut second = super::support::host();
    set_limits(&mut second, Limits::default());
    let err = second.spawn(options()).await.err().unwrap();
    assert_eq!(kind_of(&err), Some(Kind::StartFailed));
    let procs = roots.scope_dir("fugue-vendor-respawn.scope").join("cgroup.procs");
    assert_eq!(fs::read_to_string(procs).unwrap(), format!("{}\n", first.pid()));
    assert!(owned.alive());
    let dir = roots.scope_dir("fugue-vendor-respawn.scope");
    stop_and_empty(first, move || mark_empty(&dir)).await;
}
