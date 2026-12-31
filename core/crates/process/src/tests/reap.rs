use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::support::*;
use crate::{kind_of, reap, Identity, Kind, Paths, ReapOptions, Reason, StopProof, StopStatus};

const PID: i32 = 4242;
const UNIT: &str = "fugue-vendor-vanished.scope";

fn options(roots: &Roots) -> ReapOptions {
    ReapOptions { paths: roots.paths(), kill_wait: Duration::from_millis(200) }
}

fn identity(token: &str, unit: &str) -> Identity {
    Identity { pid: PID, start_token: token.to_owned(), scope_unit: unit.to_owned() }
}

fn unknown(reason: Reason) -> StopProof {
    StopProof { status: StopStatus::Unknown, reason }
}

type Setup = fn(&Roots);

/// The FUG-609 rules: what a scope with no directory, or an unusual one, proves.
#[tokio::test]
async fn a_vanished_scope_is_proved_only_on_complete_evidence() {
    let same = format!("{BOOT}:500");
    let old = "boot-earlier:500".to_owned();
    let gone = StopProof { status: StopStatus::Proved, reason: Reason::ScopeRemoved };
    let rebooted = StopProof { status: StopStatus::Proved, reason: Reason::BootChanged };
    let unproved = unknown(Reason::ScopeUnverified);
    let nothing: Setup = |_| {};
    let lives: Setup = |r| r.stat(PID, "S", 500);
    let unreadable_stat: Setup = |r| fs::create_dir_all(r.proc.join(format!("{PID}/stat"))).unwrap();
    let locked: Setup = |r| {
        let dir = r.cgroup.join(manager_rel()).join("locked.slice");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).unwrap();
    };
    let two: Setup = |r| {
        for slice in ["a.slice", "b.slice"] {
            fs::create_dir_all(r.cgroup.join(manager_rel()).join(slice).join(UNIT)).unwrap();
        }
    };
    let no_manager: Setup = |r| fs::remove_dir_all(r.cgroup.join(manager_rel())).unwrap();
    let cases: Vec<(&str, String, Setup, StopProof)> = vec![
        ("no directory and no process", same.clone(), nothing, gone),
        ("pid reused", same.clone(), |r| r.stat(PID, "S", 900), gone),
        (
            "the process is being removed",
            same.clone(),
            |r| {
                write(&r.proc.join(format!("{PID}/stat")), &format!("{PID} (v) R 0 -1 -1 0 -1 4 0 0 0 0 0 0 0 0 20 0 0 0 500 0\n"));
            },
            gone,
        ),
        ("only a zombie is left", same.clone(), |r| r.stat(PID, "Z", 500), gone),
        ("recorded process still lives", same.clone(), lives, unproved),
        ("process cannot be read", same.clone(), unreadable_stat, unproved),
        ("no recorded token", String::new(), nothing, unproved),
        ("token is not a token", "garbage".to_owned(), lives, unproved),
        ("token without a start time", BOOT.to_owned(), lives, unproved),
        ("token with a padded number", format!("{BOOT}:0500"), lives, unproved),
        ("token with a trailing space", format!("{same} "), lives, unproved),
        ("token with a padded boot id", format!(" {same}"), lives, unproved),
        ("unreadable subtree", same.clone(), locked, unproved),
        ("no user manager cgroup", same.clone(), no_manager, unproved),
        ("user manager unresolvable", same.clone(), |r| fs::remove_dir_all(r.proc.join("self")).unwrap(), unproved),
        ("boot id unreadable", old.clone(), |r| fs::remove_dir_all(r.proc.join("sys")).unwrap(), unproved),
        ("two directories", same.clone(), two, unproved),
        ("two directories after a reboot", old.clone(), two, unproved),
        ("earlier boot", old.clone(), nothing, rebooted),
        ("earlier boot with no user manager", old.clone(), no_manager, rebooted),
    ];
    // Root lists a mode 0 directory, so that case says nothing there.
    let root = rustix::process::getuid().is_root();
    for (name, token, setup, want) in cases {
        if root && name == "unreadable subtree" {
            continue;
        }
        let roots = Roots::new();
        setup(&roots);
        let outcome = reap(&identity(&token, UNIT), &options(&roots)).await;
        assert_eq!(outcome.proof, want, "{name}");
        let proved = want.status == StopStatus::Proved;
        assert_eq!(outcome.tree_confirmed_gone(), proved, "{name}");
        assert_eq!(outcome.error.as_ref().and_then(|err| kind_of(err)), (!proved).then_some(Kind::IdentityMismatch), "{name}");
        // A directory left without permissions would stay in the temporary directory for ever.
        let locked = roots.cgroup.join(manager_rel()).join("locked.slice");
        if locked.is_dir() {
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::remove_dir_all(&roots.cgroup).unwrap();
    }
}

#[tokio::test]
async fn a_reap_refuses_what_it_cannot_name() {
    let roots = Roots::new();
    for bad in ["other.scope", "fugue-vendor-.scope", "fugue-vendor-../x.scope"] {
        let outcome = reap(&identity("t", bad), &options(&roots)).await;
        assert_eq!(outcome.proof, unknown(Reason::ScopeUnverified));
    }
    for (pid, token) in [(1, "t"), (0, "t"), (-5, "t"), (PID, "")] {
        let outcome = reap(&Identity { pid, start_token: token.to_owned(), scope_unit: String::new() }, &options(&roots)).await;
        assert_eq!(outcome.proof, unknown(Reason::IdentityMismatch));
        assert_eq!(outcome.error.unwrap().code(), Code::InvalidArgument);
    }
}

#[tokio::test]
async fn an_unreadable_recorded_process_is_not_gone() {
    let breaks: [Setup; 2] =
        [|r| fs::create_dir_all(r.proc.join(format!("{PID}/stat"))).unwrap(), |r| fs::remove_dir_all(r.proc.join("sys")).unwrap()];
    for broken in breaks {
        let roots = Roots::new();
        broken(&roots);
        let outcome = reap(&identity(&format!("{BOOT}:500"), ""), &options(&roots)).await;
        assert_eq!(outcome.proof, unknown(Reason::ProcessUnreadable));
        assert_eq!(outcome.error.as_ref().and_then(|err| kind_of(err)), Some(Kind::Unreadable));
    }
}

/// FUG-589: without a scope, a leader that is gone proves nothing about a `setsid` child.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_dead_leader_with_a_live_setsid_child_is_not_proved_stopped() {
    let proc = host().spawn(vendor("setsid sleep 1000 & echo \"CHILD $!\"; echo READY; exec sleep 1000")).await.unwrap();
    let leader = Owned::new(proc.pid());
    let mut stdout = proc.take_stdout().unwrap();
    let child = Owned::new(pid_line(&mut stdout, "CHILD ").await);
    own_group(child.pid).await;
    let recorded = proc.identity().clone();
    leader.kill();
    proc.wait().await.unwrap();
    let outcome = reap(&recorded, &ReapOptions::default()).await;
    assert_eq!(outcome.proof, unknown(Reason::LeaderGone));
    assert!(!outcome.tree_confirmed_gone());
    assert_eq!(outcome.error.as_ref().and_then(|err| kind_of(err)), Some(Kind::LeaderGone));
    assert!(outcome.leader_confirmed_gone);
    assert!(child.alive(), "an unrecorded process is not signalled");
    // After a reboot it is proved.
    let mut earlier = recorded;
    earlier.start_token = "boot-earlier:500".to_owned();
    let outcome = reap(&earlier, &ReapOptions::default()).await;
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Proved, reason: Reason::BootChanged });
}

#[tokio::test]
async fn a_stale_token_signals_nothing_and_a_matching_one_reaps_the_tree() {
    let (proc, owned) = ready(&host(), vendor(IGNORE_ALL)).await;
    let mut stale = proc.identity().clone();
    stale.start_token.push('1');
    let outcome = reap(&stale, &ReapOptions::default()).await;
    assert!(!outcome.tree_confirmed_gone());
    assert!(owned.alive());
    // A loaded macOS runner took longer than the second a host waits.
    let patient = ReapOptions { kill_wait: Duration::from_secs(20), ..ReapOptions::default() };
    let outcome = reap(proc.identity(), &patient).await;
    assert_eq!(outcome.proof, unknown(Reason::GroupEmpty));
    assert!(outcome.tree_confirmed_gone());
    owned.gone().await;
}

#[tokio::test]
async fn a_scope_with_members_is_killed_and_proved_once_empty() {
    let roots = Roots::new();
    let (orphan, _owned) = ready(&host(), vendor(SLEEP)).await;
    // Nothing outside the user manager counts: not even an empty directory of the same name.
    let outside = roots.cgroup.join("system.slice").join(UNIT);
    write(&outside.join("cgroup.events"), "populated 0\n");
    roots.stat(PID, "S", 333);
    let alive = identity(&format!("{BOOT}:333"), UNIT);
    assert_eq!(reap(&alive, &options(&roots)).await.proof, unknown(Reason::ScopeUnverified));

    let dir = roots.scope_dir(UNIT);
    write(&dir.join("cgroup.events"), "populated 1\n");
    // The only member sits in a nested cgroup.
    write(&dir.join("cgroup.procs"), "");
    write(&dir.join("nested/cgroup.procs"), &format!("{}\n", orphan.pid()));
    roots.place(orphan.pid(), &format!("{UNIT}/nested"));
    let old = identity("boot-earlier:111", UNIT);
    // Never emptied: killed, waited for, and not proved.
    assert_eq!(reap(&old, &options(&roots)).await.proof, unknown(Reason::GroupNotEmpty));
    assert!(orphan.wait().await.unwrap().signal.is_some(), "the nested member was signalled");
    let emptying = {
        let dir = dir.clone();
        tokio::spawn(async move {
            tokio::task::yield_now().await;
            mark_empty(&dir);
        })
    };
    write(&dir.join("cgroup.kill"), "0");
    let outcome = reap(&old, &ReapOptions { paths: roots.paths(), kill_wait: Duration::from_secs(20) }).await;
    emptying.await.unwrap();
    assert_eq!(outcome.proof, StopProof { status: StopStatus::Proved, reason: Reason::CgroupEmpty });
    assert_eq!(fs::read_to_string(dir.join("cgroup.kill")).unwrap(), "1");

    // Two directories of the name are refused.
    fs::create_dir_all(roots.cgroup.join(manager_rel()).join("background.slice").join(UNIT)).unwrap();
    assert_eq!(reap(&old, &options(&roots)).await.proof, unknown(Reason::ScopeUnverified));
}

#[test]
fn a_system_without_scopes_keeps_a_recorded_unit_unproved() {
    // Paths without overrides use procfs on Linux only.
    assert_eq!(Paths::default().uses_procfs(), cfg!(target_os = "linux"));
}
