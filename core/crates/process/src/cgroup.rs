//! A verified cgroup v2 scope.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rustix::io::Errno;

use crate::cgroup_walk::{find_unit, list_procs, Disk};
use crate::procstat::{cgroup_path_of_unit, events_unpopulated, user_manager_path};
use crate::signal::{signal_verified, Sig};

pub(crate) const UNIT_PREFIX: &str = "fugue-vendor-";
pub(crate) const UNIT_SUFFIX: &str = ".scope";

pub(crate) fn valid_unit(unit: &str) -> bool {
    unit.starts_with(UNIT_PREFIX)
        && unit.ends_with(UNIT_SUFFIX)
        && unit.len() > UNIT_PREFIX.len() + UNIT_SUFFIX.len()
        && !unit.contains('/')
        && !unit.contains("..")
}

/// The unit name from the session id alone, so that a respawn of a session targets the same unit
/// and systemd refuses it while the old scope still has processes (F9.9e).
pub(crate) fn unit_name(session_id: &str) -> Option<String> {
    let clean: String =
        session_id.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    (!clean.trim_matches(['-', '_']).is_empty()).then(|| format!("{UNIT_PREFIX}{clean}{UNIT_SUFFIX}"))
}

#[cfg(test)]
pub(crate) type Signaller = Box<dyn Fn(i32, Sig) -> Result<(), Errno> + Send + Sync>;

pub(crate) struct Scope {
    pub(crate) unit: String,
    pub(crate) dir: PathBuf,
    proc_root: PathBuf,
    /// The path of the scope as `/proc/<pid>/cgroup` spells it.
    rel: String,
    /// Replaces the signal to a member: tests cannot make one the host may not signal.
    #[cfg(test)]
    pub(crate) signaller: std::sync::OnceLock<Signaller>,
}

impl Scope {
    pub(crate) fn new(unit: String, cgroup_root: &Path, proc_root: &Path, rel: String) -> Self {
        Self {
            unit,
            dir: cgroup_root.join(&rel),
            proc_root: proc_root.to_owned(),
            rel,
            #[cfg(test)]
            signaller: std::sync::OnceLock::new(),
        }
    }

    /// Whether no process is left in the scope or below it. `cgroup.events` covers nested
    /// cgroups; the processes are listed only when it cannot be read.
    pub(crate) fn empty(&self) -> Result<bool, String> {
        if let Ok(events) = fs::read_to_string(self.dir.join("cgroup.events")) {
            return Ok(events_unpopulated(&events));
        }
        match self.procs() {
            (pids, None) => Ok(pids.is_empty()),
            (_, Some(unread)) => Err(unread),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.empty() == Ok(true)
    }

    pub(crate) fn procs(&self) -> (Vec<i32>, Option<String>) {
        list_procs(&Disk(&self.dir))
    }

    /// Whether the kernel places `pid` in the scope or below it. It lists nothing, so no other
    /// cgroup of the tree can make the answer fail.
    pub(crate) fn holds(&self, pid: i32) -> Result<bool, String> {
        let content = fs::read_to_string(self.proc_root.join(format!("{pid}/cgroup")))
            .map_err(|err| format!("read the cgroup of pid {pid}: {}", err.kind()))?;
        let rel = content.lines().find_map(|line| line.trim().strip_prefix("0::/"));
        match rel {
            Some(rel) if !self.rel.is_empty() => {
                Ok(rel == self.rel || rel.strip_prefix(&self.rel).is_some_and(|below| below.starts_with('/')))
            }
            _ => Err(format!("no cgroup of pid {pid} to compare with {}", self.unit)),
        }
    }

    fn signal_member(&self, pid: i32, signal: Sig) -> Result<(), Errno> {
        #[cfg(test)]
        if let Some(signaller) = self.signaller.get() {
            return signaller(pid, signal);
        }
        signal_verified(pid, signal, || self.holds(pid) == Ok(true))
    }

    /// Signals every member but `skip`, each verified to be in the scope as it is signalled. A
    /// listing that could not finish signals what it read: the scope is not read as empty while
    /// it has members.
    pub(crate) fn signal(&self, signal: Sig, skip: i32) -> Result<(), (i32, Errno)> {
        let (pids, _) = self.procs();
        let mut refused = Ok(());
        for pid in pids {
            if pid > 1 && pid != skip {
                if let Err(err) = self.signal_member(pid, signal) {
                    refused = Err((pid, err));
                }
            }
        }
        refused
    }

    /// Writes `cgroup.kill` (Linux 5.14 and later), or else kills each member.
    pub(crate) fn kill(&self, skip: i32) -> Result<(), (i32, Errno)> {
        if write_kill(&self.dir).is_ok() {
            return Ok(());
        }
        self.signal(Sig::KILL, skip)
    }
}

fn write_kill(dir: &Path) -> io::Result<()> {
    fs::OpenOptions::new().write(true).truncate(true).open(dir.join("cgroup.kill"))?.write_all(b"1")
}

fn manager_rel(proc_root: &Path) -> Option<String> {
    let own = fs::read_to_string(proc_root.join("self/cgroup")).ok()?;
    user_manager_path(&own, rustix::process::getuid().as_raw())
}

/// The scope of `pid` if the kernel places it in a directory named `unit` inside the current
/// user's systemd manager.
pub(crate) fn verify(cgroup_root: &Path, proc_root: &Path, pid: i32, unit: &str) -> Option<Scope> {
    if !valid_unit(unit) || pid <= 1 {
        return None;
    }
    let manager = manager_rel(proc_root)?;
    let content = fs::read_to_string(proc_root.join(format!("{pid}/cgroup"))).ok()?;
    let rel = cgroup_path_of_unit(&content, unit)?;
    if !rel.strip_prefix(&manager).is_some_and(|below| below.starts_with('/')) {
        return None;
    }
    let scope = Scope::new(unit.to_owned(), cgroup_root, proc_root, rel.to_owned());
    scope.dir.is_dir().then_some(scope)
}

/// The directories named `unit` in the user's systemd manager, and nowhere else, and whether the
/// search was complete: an incomplete one that finds nothing says nothing about the unit.
pub(crate) fn search(cgroup_root: &Path, proc_root: &Path, unit: &str) -> (Vec<Scope>, bool) {
    let Some(manager) = manager_rel(proc_root).filter(|_| valid_unit(unit)) else { return (Vec::new(), false) };
    let root = cgroup_root.join(&manager);
    if !root.is_dir() {
        return (Vec::new(), false);
    }
    let (matches, complete) = find_unit(&Disk(&root), unit);
    let scopes = matches.iter().filter_map(|at| {
        let rel = format!("{manager}/{}", at.to_str()?);
        Some(Scope::new(unit.to_owned(), cgroup_root, proc_root, rel))
    });
    let scopes: Vec<Scope> = scopes.collect();
    let complete = complete && scopes.len() == matches.len();
    (scopes, complete)
}
