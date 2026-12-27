//! The children this process started itself (FUG-655). A host that adopts the orphans of its
//! descendants reaps the zombies among its children, and must never take the exit status that one
//! of its own waits for. So every spawn of the core goes through [`spawn`] or [`spawn_vendor`],
//! which list the child before anyone judges the children again.
//!
//! What one of the host's own commands detaches must outlive a host exit, so [`spawn`] also marks
//! the child's environment as the host's own.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rustix::io::Errno;
use tokio::process::{Child, Command};

/// The variable that says a process came from one of the host's own commands.
pub const OWN_MARK: &str = "FUGUE_OWN_ID";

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

/// The fields behind the command name, which is in parentheses and may hold anything. The state
/// is the first of them.
fn fields(line: &str) -> Option<Vec<&str>> {
    Some(line.get(line.rfind(')')? + 1..)?.split_ascii_whitespace().take(21).collect())
}

fn parse(line: &str) -> Option<Stat> {
    let fields = fields(line)?;
    let threads: u64 = fields.get(17)?.parse().ok()?;
    Some(Stat {
        ppid: fields.get(1)?.parse().ok()?,
        start: fields.get(19)?.parse().ok()?,
        zombie: matches!(*fields.first()?, "Z" | "X" | "x") && threads <= 1,
    })
}

/// Whether an error of a read under `/proc` says that the process is not there.
fn not_there(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::NotFound || err.raw_os_error() == Some(Errno::SRCH.raw_os_error())
}

/// Whether `pid` has ended or is ending, so that what was read of it may be empty for that
/// reason: it is gone, or it has one thread left and is a zombie or has given its memory up. A
/// main thread that ended while others run reads as both. `proc` is the root of the table.
pub fn ended(proc: &Path, pid: i32) -> bool {
    match std::fs::read(proc.join(format!("{pid}/stat"))) {
        Ok(line) => fields(&String::from_utf8_lossy(&line)).is_some_and(|fields| {
            let over = matches!(fields.first(), Some(&("Z" | "X" | "x"))) || fields.get(20) == Some(&"0");
            over && fields.get(17).and_then(|threads| threads.parse::<u64>().ok()).is_some_and(|threads| threads <= 1)
        }),
        Err(err) => not_there(&err),
    }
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

    /// Forgets the children that are gone. `start` reads the start time of the process that has
    /// a pid now. Only a confirmed end or another start time forgets one: an error that says
    /// nothing, such as no descriptor left, keeps it, or its status would be taken later.
    pub fn prune(&mut self, start: impl Fn(i32) -> io::Result<u64>) {
        self.0.retain(|&pid, listed| match start(pid) {
            Ok(now) => *listed == 0 || *listed == now,
            Err(err) => !not_there(&err),
        });
    }
}

struct Listing {
    own: Own,
    /// Spawns that have forked, or are about to, and have not listed their child.
    under_way: usize,
    mark: String,
    /// Told when the last of the spawns under way has listed its child.
    idle: Box<dyn Fn() + Send>,
}

impl Listing {
    fn enter(&mut self) {
        self.under_way += 1;
    }

    fn leave(&mut self) {
        self.under_way -= 1;
        if self.under_way == 0 {
            (self.idle)();
        }
    }

    /// The listed children, unless one may not be listed yet.
    fn complete(&mut self) -> Option<&mut Own> {
        (self.under_way == 0).then_some(&mut self.own)
    }
}

/// `None` until [`list`]: nobody adopts, so nothing has to be told apart.
static LISTING: Mutex<Option<Listing>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Listing>> {
    LISTING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Counts one spawn for as long as it lives.
struct UnderWay;

impl Drop for UnderWay {
    fn drop(&mut self) {
        if let Some(listing) = lock().as_mut() {
            listing.leave();
        }
    }
}

/// Starts `command`, one of the host's own, and lists the child.
pub fn spawn(command: &mut Command) -> io::Result<Child> {
    start(command, true)
}

/// Starts a vendor's own run: as [`spawn`], without the mark of the host's own.
pub fn spawn_vendor(command: &mut Command) -> io::Result<Child> {
    start(command, false)
}

/// Spawns run side by side: one that hangs, on a mount that is gone, holds no other up.
#[allow(clippy::disallowed_methods)]
fn start(command: &mut Command, own: bool) -> io::Result<Child> {
    let under_way = lock().as_mut().map(|listing| {
        listing.enter();
        if own {
            command.env(OWN_MARK, &listing.mark);
        } else {
            command.env_remove(OWN_MARK);
        }
        UnderWay
    });
    let child = command.spawn()?;
    if let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()).filter(|_| under_way.is_some()) {
        let start = stat(pid).map_or(0, |stat| stat.start);
        if let Some(listing) = lock().as_mut() {
            listing.own.add(pid, start);
        }
    }
    Ok(child)
}

/// Starts listing. `mark` is what the host's own commands carry, `idle` is told when the spawns
/// under way are done, and `existing` adds the children that are there already.
pub fn list(mark: String, idle: impl Fn() + Send + 'static, existing: impl FnOnce(&mut Own)) {
    let mut listing = lock();
    let listing = listing.get_or_insert_with(|| Listing { own: Own::default(), under_way: 0, mark, idle: Box::new(idle) });
    existing(&mut listing.own);
}

/// Runs `look` with what is listed now. A spawn under way is not waited for, so its child may be
/// missing: for a look that cannot mean such a child anyway. `None` when nothing is listed.
pub fn listed_now<T>(look: impl FnOnce(&Own) -> T) -> Option<T> {
    lock().as_ref().map(|listing| look(&listing.own))
}

/// Runs `look` while every child is listed and none is started. `None` when nothing is listed, or
/// when spawns were under way for all of `wait`. The wait spins: it is for a process on its way
/// out, which may have no runtime left.
pub fn between_spawns<T>(wait: Duration, look: impl FnOnce(&mut Own) -> T) -> Option<T> {
    let deadline = Instant::now() + wait;
    loop {
        {
            let mut listing = lock();
            let listing = listing.as_mut()?;
            if let Some(own) = listing.complete() {
                return Some(look(own));
            }
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::yield_now();
    }
}

#[cfg(test)]
#[path = "tests/children.rs"]
mod tests;
