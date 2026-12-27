//! The children this process started itself (FUG-655). A host that adopts the orphans of its
//! descendants reaps the zombies among its children, and must never take the exit status that one
//! of its own waits for. So every spawn of the core goes through [`spawn`], which lists the child
//! before anyone else can look.

use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use tokio::process::{Child, Command};

/// What `/proc/<pid>/stat` says of a process. Linux only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub ppid: i32,
    /// Clock ticks from the boot to the start: with the pid, which process it is.
    pub start: u64,
    /// Ended and not reaped. A process whose main thread alone ended is not.
    pub zombie: bool,
}

pub fn stat(pid: i32) -> io::Result<Stat> {
    let line = std::fs::read(format!("/proc/{pid}/stat"))?;
    parse(&String::from_utf8_lossy(&line)).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn parse(line: &str) -> Option<Stat> {
    // The command name, in parentheses, may hold anything. The state follows it.
    let fields: Vec<&str> = line.get(line.rfind(')')? + 1..)?.split_ascii_whitespace().take(20).collect();
    let threads: u64 = fields.get(17)?.parse().ok()?;
    Some(Stat {
        ppid: fields.get(1)?.parse().ok()?,
        start: fields.get(19)?.parse().ok()?,
        zombie: matches!(*fields.first()?, "Z" | "X" | "x") && threads <= 1,
    })
}

/// The listed children: pid to start time, 0 where that could not be read.
#[derive(Debug, Default)]
pub struct Own(HashMap<i32, u64>);

impl Own {
    pub fn add(&mut self, pid: i32, start: u64) {
        self.0.insert(pid, start);
    }

    /// Whether the process that is `pid` and started at `start` is a listed child. One whose start
    /// is unknown keeps its number: better a zombie that stays than a status that is taken.
    pub fn holds(&self, pid: i32, start: u64) -> bool {
        self.0.get(&pid).is_some_and(|&listed| listed == 0 || listed == start)
    }

    /// Forgets the children that are gone. `start` gives the start time of the process that has
    /// a pid now, `None` when there is none.
    pub fn prune(&mut self, start: impl Fn(i32) -> Option<u64>) {
        self.0.retain(|&pid, listed| start(pid).is_some_and(|now| *listed == 0 || *listed == now));
    }
}

/// `None` until [`list`]: nobody adopts, so nothing has to be told apart.
static OWN: Mutex<Option<Own>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Own>> {
    OWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts `command` and lists the child. Nobody looks at the children meanwhile, and the child is
/// not reaped yet, so what is listed is this child.
#[allow(clippy::disallowed_methods)]
pub fn spawn(command: &mut Command) -> io::Result<Child> {
    let mut own = lock();
    let child = command.spawn()?;
    let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
    if let (Some(own), Some(pid)) = (own.as_mut(), pid) {
        own.add(pid, stat(pid).map_or(0, |stat| stat.start));
    }
    Ok(child)
}

/// Starts listing. `existing` adds the children that are there already.
pub fn list(existing: impl FnOnce(&mut Own)) {
    let mut own = lock();
    existing(own.get_or_insert_with(Own::default));
}

/// Runs `look` while no child is started. `None` when nothing is listed, or when a spawn held the
/// list past `wait`; with no `wait` it is waited for. A bounded wait spins: it is for a process on
/// its way out, which may have no runtime left.
pub fn while_no_spawn<T>(wait: Option<Duration>, look: impl FnOnce(&mut Own) -> T) -> Option<T> {
    let Some(wait) = wait else { return lock().as_mut().map(look) };
    let deadline = Instant::now() + wait;
    loop {
        let mut own = match OWN.try_lock() {
            Ok(own) => own,
            Err(TryLockError::Poisoned(own)) => own.into_inner(),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::yield_now();
                continue;
            }
            Err(TryLockError::WouldBlock) => return None,
        };
        return own.as_mut().map(look);
    }
}

#[cfg(test)]
#[path = "tests/children.rs"]
mod tests;
