//! Ending what an earlier host start left behind (vendor-runtime §11, VR-E06). It never runs a
//! command again.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::time::{sleep, Instant};

use crate::cgroup::{search, valid_unit, Scope};
use crate::error::Kind;
use crate::paths::Paths;
use crate::procfs::Procfs;
use crate::procstat::token_boot_id;
use crate::proof::{Identity, ReapOutcome, Reason, StopProof};
use crate::signal::{group_has_members, signal_verified, Sig};
use crate::spawn::POLL;
use crate::table::{recorded, still_runs, Table};
use crate::tracker::Tracker;

/// Where to look, and how long the tree has to empty after the kill.
#[derive(Debug, Clone)]
pub struct ReapOptions {
    pub paths: Paths,
    pub kill_wait: Duration,
}

impl Default for ReapOptions {
    fn default() -> Self {
        Self { paths: Paths::default(), kill_wait: Duration::from_secs(1) }
    }
}

fn done(proof: StopProof) -> ReapOutcome {
    ReapOutcome { proof, error: None, leader_confirmed_gone: false }
}

fn failed(reason: Reason, error: Error) -> ReapOutcome {
    ReapOutcome { proof: StopProof::unknown(reason), error: Some(error), leader_confirmed_gone: false }
}

async fn wait_for(limit: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(POLL).await;
    }
}

/// Ends the leftovers of a recorded session.
///
/// With a scope unit the scope is killed, and `Proved` once it reads as empty, even when the
/// leader is long gone. systemd removes an empty scope, so no directory is the normal case of a
/// dead tree: it is proved when the start token is from an earlier boot, or when the whole user
/// manager subtree was read without error and no live process has the recorded pid and token.
///
/// Without a unit the recorded process must run under the recorded token; otherwise nothing is
/// signalled. A leader that is gone proves nothing about its descendants unless the machine
/// booted again.
///
/// Both proofs assume the same machine, user, pid and cgroup namespaces as the spawn.
pub async fn reap(identity: &Identity, options: &ReapOptions) -> ReapOutcome {
    let paths = &options.paths;
    if !identity.scope_unit.is_empty() {
        if !valid_unit(&identity.scope_unit) {
            return failed(Reason::ScopeUnverified, Kind::IdentityMismatch.because("invalid scope unit"));
        }
        if !paths.uses_procfs() {
            return failed(Reason::ScopeUnavailable, Kind::IdentityMismatch.error());
        }
        return reap_scope(identity, options).await;
    }
    if identity.pid <= 1 || identity.start_token.is_empty() {
        let error = Error::wrap(Code::InvalidArgument, "reap requires positive pid and start_token", Kind::IdentityMismatch.error());
        return failed(Reason::IdentityMismatch, error);
    }
    #[cfg(target_os = "macos")]
    if !paths.uses_procfs() {
        let init = crate::macos::init_start();
        let earlier_boot = init.is_some_and(|init| crate::procstat::started_before(&identity.start_token, init));
        return reap_recorded(identity, options, Arc::new(crate::macos::Sysctl), earlier_boot).await;
    }
    let procfs = Arc::new(Procfs::new(paths.proc_root()));
    let booted = procfs.boot_id().ok().and_then(|now| Some(token_boot_id(&identity.start_token)? != now));
    if booted == Some(true) {
        return done(StopProof::proved(Reason::BootChanged));
    }
    reap_recorded(identity, options, procfs, false).await
}

async fn reap_scope(identity: &Identity, options: &ReapOptions) -> ReapOutcome {
    let paths = &options.paths;
    let (mut scopes, complete) = search(paths.cgroup_root(), paths.proc_root(), &identity.scope_unit);
    if scopes.is_empty() {
        if let Some(reason) = vanished(identity, &Procfs::new(paths.proc_root()), complete) {
            return done(StopProof::proved(reason));
        }
    }
    let found = scopes.len();
    let scope: Scope = match scopes.pop() {
        Some(scope) if complete && found == 1 => scope,
        _ => {
            let why = format_args!("expected 1 scope directory, found {found}, search complete: {complete}");
            return failed(Reason::ScopeUnverified, Kind::IdentityMismatch.because(why));
        }
    };
    if scope.is_empty() {
        return done(StopProof::proved(Reason::CgroupEmpty));
    }
    if let Err((_, err)) = scope.kill(0) {
        let cause = std::io::Error::from(err);
        return failed(Reason::KillFailed, Error::wrap(fugue_platform::errcode::code_of(&cause), "reap cgroup", cause));
    }
    if wait_for(options.kill_wait, || scope.is_empty()).await {
        done(StopProof::proved(Reason::CgroupEmpty))
    } else {
        done(StopProof::unknown(Reason::GroupNotEmpty))
    }
}

/// Why the tree of a scope with no directory is confirmed gone, if it is. `searched` says the
/// search for the directory was complete.
fn vanished(identity: &Identity, procfs: &Procfs, searched: bool) -> Option<Reason> {
    // Without the current boot id neither proof can be made, and a failed read of it must not
    // pass for a process that does not exist.
    let boot_id = procfs.boot_id().ok()?;
    if token_boot_id(&identity.start_token)? != boot_id {
        return Some(Reason::BootChanged);
    }
    (searched && !still_runs(procfs, identity.pid, &identity.start_token)).then_some(Reason::ScopeRemoved)
}

/// The answer for a recorded leader that does not run. A setsid child may outlive it and cannot
/// be found from here (FUG-589), so nothing is signalled and nothing is proved.
fn leader_missing(table: &dyn Table, pid: i32, token: &str, earlier_boot: bool) -> ReapOutcome {
    if earlier_boot {
        return done(StopProof::proved(Reason::BootChanged));
    }
    // A pid is not reused while its old group has members, so a new holder's group is not ours.
    let grouped = group_has_members(pid) && !matches!(table.start_token(pid), Ok(now) if now != token);
    let reason = if grouped { Reason::GroupNotEmpty } else { Reason::LeaderGone };
    let mut outcome = failed(reason, Kind::LeaderGone.because(format_args!("pid {pid}")));
    outcome.leader_confirmed_gone = !grouped;
    outcome
}

fn unreadable(pid: i32) -> ReapOutcome {
    failed(Reason::ProcessUnreadable, Kind::Unreadable.because(format_args!("pid {pid}")))
}

pub(crate) async fn reap_recorded(identity: &Identity, options: &ReapOptions, table: Arc<dyn Table>, earlier_boot: bool) -> ReapOutcome {
    let Identity { pid, start_token: token, .. } = identity;
    let pid = *pid;
    match recorded(&*table, pid, token) {
        Err(_) => return unreadable(pid),
        Ok(true) => {}
        Ok(false) => return leader_missing(&*table, pid, token, earlier_boot),
    }
    let tracker = Tracker::new(pid, token, Arc::clone(&table), true);
    // Not this host's child: its group is taken only while a tracked process is in it.
    tracker.leader_held.store(false, Ordering::Release);
    tracker.leader_exited.store(true, Ordering::Release);
    // Nothing is signalled before the tree was read with its leader in it: killing the leader
    // first would cut a setsid child off for good.
    let Ok(by_pid) = tracker.snapshot() else { return unreadable(pid) };
    if by_pid.get(&pid).is_none_or(|entry| &entry.token != token) {
        return leader_missing(&*table, pid, token, earlier_boot);
    }
    // One by one, never by group number: the leader is not this host's to keep unreaped.
    let verify = || recorded(&*table, pid, token) == Ok(true);
    let mut refused = signal_verified(pid, Sig::KILL, verify).err();
    refused = tracker.signal(Sig::KILL).err().map(|(_, err)| err).or(refused);
    if let Some(err) = refused {
        let cause = std::io::Error::from(err);
        return failed(Reason::KillFailed, Error::wrap(fugue_platform::errcode::code_of(&cause), "kill reaped tree", cause));
    }
    let gone = wait_for(options.kill_wait, || {
        // What was forked while the others were killed is found by this read.
        let _ = tracker.signal(Sig::KILL);
        let now = table.start_token(pid);
        let reused = matches!(&now, Ok(now) if now != token);
        now.ok().as_ref() != Some(token) && (reused || !tracker.group_occupied()) && !tracker.has_live_descendants()
    })
    .await;
    done(StopProof::unknown(if gone { Reason::GroupEmpty } else { Reason::GroupNotEmpty }))
}
