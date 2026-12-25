//! From one `git ls-files` answer to the changes the shadow index needs: what to drop, what to
//! read again, what is new and what is left out. Only paths git reports as changed are looked at;
//! nothing is opened through a link.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{self, Result};
use crate::exclude::{is_denied, Protected};
use crate::limits::{Limits, Skip, SkipReason};
use crate::safefs::{Entry, Tree};

/// A file that is not in the index yet.
pub(crate) struct Candidate {
    pub(crate) path: Vec<u8>,
    /// The git mode the file gets.
    pub(crate) mode: &'static str,
}

#[derive(Default)]
pub(crate) struct Plan {
    pub(crate) remove: Vec<Vec<u8>>,
    /// Tracked files to read again.
    pub(crate) refresh: Vec<Vec<u8>>,
    pub(crate) add: Vec<Candidate>,
    pub(crate) skipped: Vec<Skip>,
    /// The entries of the index before this run, and those that stay.
    pub(crate) tracked: usize,
    pub(crate) kept: usize,
}

struct Listing<'a> {
    cached: Vec<&'a [u8]>,
    changed: HashSet<&'a [u8]>,
    others: Vec<&'a [u8]>,
}

fn listing(raw: &[u8]) -> Listing<'_> {
    let mut out = Listing { cached: Vec::new(), changed: HashSet::new(), others: Vec::new() };
    for record in raw.split(|b| *b == 0) {
        let [tag, b' ', path @ ..] = record else { continue };
        match tag {
            b'?' => out.others.push(path),
            b'C' | b'R' => {
                out.changed.insert(path);
            }
            _ => out.cached.push(path),
        }
    }
    out
}

pub(crate) struct Scanner<'a> {
    pub(crate) tree: &'a Tree,
    pub(crate) work_tree: &'a Path,
    pub(crate) limits: &'a Limits,
    pub(crate) protected: &'a Protected,
    pub(crate) cancel: &'a AtomicBool,
}

impl Scanner<'_> {
    pub(crate) fn plan(&self, raw: &[u8]) -> Result<Plan> {
        let listing = listing(raw);
        let mut plan = Plan { tracked: listing.cached.len(), ..Plan::default() };
        let mut removed: HashSet<&[u8]> = HashSet::new();
        for &path in &listing.cached {
            self.live()?;
            if self.denied(path) {
                removed.insert(path);
                plan.skipped.push(Skip { path: path.to_vec(), reason: SkipReason::Excluded, bytes: 0 });
            } else if listing.changed.contains(path) {
                self.changed(path, &mut plan, &mut removed);
            } else if !self.tree.reachable(path) {
                // Git follows a link on the way, so it saw no change.
                removed.insert(path);
            }
        }
        plan.kept = listing.cached.len() - removed.len();
        if plan.kept + listing.others.len() > self.limits.max_files {
            return Err(error::too_large("the project exceeds the file ceiling"));
        }
        for &path in &listing.others {
            self.live()?;
            self.candidate(path, &mut plan);
        }
        plan.refresh.retain(|path| !removed.contains(path.as_slice()));
        plan.remove = listing.cached.iter().filter(|path| removed.contains(*path)).map(|path| path.to_vec()).collect();
        Ok(plan)
    }

    fn live(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(error::unavailable("the snapshot was stopped"));
        }
        Ok(())
    }

    fn denied(&self, path: &[u8]) -> bool {
        is_denied(path) || self.protected.covers(&self.work_tree.join(OsStr::from_bytes(path)))
    }

    /// A tracked file git sees as changed or gone.
    fn changed<'p>(&self, path: &'p [u8], plan: &mut Plan, removed: &mut HashSet<&'p [u8]>) {
        match self.tree.lookup(path) {
            Entry::Regular { size, .. } if size > self.limits.max_file_bytes => {
                removed.insert(path);
                plan.skipped.push(Skip { path: path.to_vec(), reason: SkipReason::TooLarge, bytes: size });
            }
            Entry::Regular { .. } if self.tree.open_regular(path).is_ok() => plan.refresh.push(path.to_vec()),
            Entry::Symlink => plan.refresh.push(path.to_vec()),
            // The old entry stays: a file that cannot be read is not a deleted one.
            Entry::Regular { .. } | Entry::Unreadable => {
                plan.skipped.push(Skip { path: path.to_vec(), reason: SkipReason::Unreadable, bytes: 0 });
            }
            Entry::Missing | Entry::Dir | Entry::Other => {
                removed.insert(path);
            }
        }
    }

    fn candidate(&self, raw: &[u8], plan: &mut Plan) {
        let path = raw.strip_suffix(b"/").unwrap_or(raw);
        if path.is_empty() {
            return;
        }
        let mut skip = |reason, bytes| plan.skipped.push(Skip { path: path.to_vec(), reason, bytes });
        if self.denied(path) {
            return skip(SkipReason::Excluded, 0);
        }
        let mode = match self.tree.lookup(path) {
            Entry::Missing | Entry::Unreadable => return skip(SkipReason::Unreadable, 0),
            Entry::Dir => {
                if self.tree.has_git(path) {
                    skip(SkipReason::NestedRepo, 0);
                }
                return;
            }
            Entry::Other => return,
            Entry::Regular { size, .. } if size > self.limits.max_file_bytes => return skip(SkipReason::TooLarge, size),
            // A name git ended with a slash is a directory, whatever is there now.
            _ if raw.ends_with(b"/") => return,
            Entry::Regular { exec, .. } => {
                if exec {
                    "100755"
                } else {
                    "100644"
                }
            }
            Entry::Symlink => "120000",
        };
        plan.add.push(Candidate { path: path.to_vec(), mode });
    }
}
