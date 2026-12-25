//! The periodic read of a table that can be listed cheaply.

use std::collections::HashSet;
use std::io;
use std::sync::Arc;

#[cfg(test)]
use crate::table::{index, Table};
use crate::table::{Entry, SweepResult};

/// Reads one table periodically. `reread` forgets what earlier sweeps settled.
pub(crate) trait Sweeper: Send {
    fn sweep(&mut self, reread: bool) -> io::Result<SweepResult>;
}

/// Reads the whole table each time.
#[cfg(test)]
pub(crate) struct WholeSweeper(pub Arc<dyn Table>);

#[cfg(test)]
impl Sweeper for WholeSweeper {
    fn sweep(&mut self, _reread: bool) -> io::Result<SweepResult> {
        Ok(SweepResult::Whole(index(self.0.scan()?)))
    }
}

/// One read of one listed process.
pub(crate) struct Read {
    pub entry: Entry,
    pub kernel_thread: bool,
}

/// A table whose pids can be listed without reading each process.
pub(crate) trait Listed: Send + Sync {
    fn list(&self) -> io::Result<Vec<i32>>;
    /// `Ok(None)` is a process that is gone, a zombie or hidden from this user.
    fn read(&self, pid: i32) -> io::Result<Option<Read>>;
    /// How many processes were ever created, where the system counts them.
    fn forks(&self) -> Option<u64>;
}

/// How many reads of new processes may each lose one before a read of the table gives up.
const SETTLE_ROUNDS: usize = 16;

/// Reads every process, so that none is missed for having been forked while the table was read.
/// A process that was listed and is gone by its read may have left a child the listing does not
/// hold, so the table is listed again and what is new is read. It is settled once every new
/// process was read: a busy machine that only starts processes does not keep it unsettled.
pub(crate) fn read_settled(table: &dyn Listed) -> io::Result<Vec<Entry>> {
    let (mut seen, mut entries) = (HashSet::new(), Vec::new());
    for _ in 0..SETTLE_ROUNDS {
        let mut lost = false;
        for pid in table.list()? {
            if seen.insert(pid) {
                match table.read(pid)? {
                    Some(read) => entries.push(read.entry),
                    None => lost = true,
                }
            }
        }
        if !lost {
            return Ok(entries);
        }
    }
    Err(io::Error::other("the process table did not settle"))
}

/// Listing costs a tenth of reading every process, so it reads only the processes it has not
/// settled yet. That is sound for discovering descendants: a settled process that is not one of
/// them cannot become one, because a process is only ever re-parented to an ancestor, and the
/// kernel reuses a pid only after going round the whole pid space. Everything that answers a
/// question about a tree (peer check, stop, empty check) reads the whole table instead.
///
/// With everything settled and no fork since, the listing is skipped too, and so is a reread when
/// no process was created since the last read of them all: it could find nothing new.
pub(crate) struct ListingSweeper<T> {
    source: Arc<T>,
    seen: HashSet<i32>,
    /// Kernel threads, which no reread reads again: they are about half of an idle machine.
    kernel: HashSet<i32>,
    forked: Option<u64>,
    quiet: bool,
    /// The fork count at the last read of every process.
    whole: Option<u64>,
}

impl<T: Listed> ListingSweeper<T> {
    pub(crate) fn new(source: Arc<T>) -> Self {
        Self { source, seen: HashSet::new(), kernel: HashSet::new(), forked: None, quiet: false, whole: None }
    }
}

impl<T: Listed> Sweeper for ListingSweeper<T> {
    fn sweep(&mut self, reread: bool) -> io::Result<SweepResult> {
        // Counted before the listing: a fork during it is read next time.
        let forked = self.source.forks();
        // Forgotten before the listing, so a sweep that fails does not lose the request.
        if reread && !(self.quiet && forked.is_some() && forked == self.whole) {
            self.seen.clear();
            self.quiet = false;
        }
        let everything = self.seen.is_empty();
        if forked.is_some() && self.quiet && forked == self.forked {
            return Ok(SweepResult::Unchanged);
        }
        let listed: HashSet<i32> = self.source.list()?.into_iter().collect();
        self.kernel.retain(|pid| listed.contains(pid));
        let mut next = HashSet::with_capacity(listed.len());
        let mut entries = Vec::new();
        let mut unread = false;
        for &pid in &listed {
            if self.seen.contains(&pid) || self.kernel.contains(&pid) {
                next.insert(pid);
                continue;
            }
            // An unreadable process stays unsettled and is read again.
            match self.source.read(pid) {
                Ok(Some(read)) if read.kernel_thread => {
                    self.kernel.insert(pid);
                    next.insert(pid);
                }
                Ok(Some(read)) => entries.push(read.entry),
                Ok(None) => {}
                Err(_) => unread = true,
            }
        }
        settle(&mut next, &entries);
        self.quiet = !unread && entries.iter().all(|entry| next.contains(&entry.pid));
        self.seen = next;
        self.forked = forked;
        if everything && !unread {
            self.whole = forked;
        }
        Ok(SweepResult::Partial { entries, listed })
    }
}

/// Marks the entries whose parent is settled, all the way down. Any other is read again: its
/// parent may turn out to be a descendant on a later sweep, and then so is it.
fn settle(settled: &mut HashSet<i32>, entries: &[Entry]) {
    let mut grew = true;
    while grew {
        grew = false;
        for entry in entries {
            if !settled.contains(&entry.pid) && (entry.ppid <= 1 || settled.contains(&entry.ppid)) {
                settled.insert(entry.pid);
                grew = true;
            }
        }
    }
}
