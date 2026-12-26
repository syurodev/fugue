//! From one `git ls-files` answer to the changes the shadow index needs: what to drop, what to
//! read again, what is new and what is left out. Only paths git reports as changed are looked at;
//! nothing is opened through a link. A file the user's git tracks is recorded whatever a rule or
//! the deny list says.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{self, Result};
use crate::exclude::{denied_unless_open, Protected};
use crate::limits::{Limits, Skip, SkipReason};
use crate::safefs::{Entry, Tree};

/// A file that is not in the index yet.
#[derive(Clone)]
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
    /// The entries of the index that leave it because a rule came to cover them.
    pub(crate) dropped: Vec<Vec<u8>>,
    /// The entries of the index before this run, and those that stay.
    pub(crate) tracked: usize,
    pub(crate) kept: usize,
}

pub(crate) struct Listing<'a> {
    cached: Vec<&'a [u8]>,
    changed: HashSet<&'a [u8]>,
    /// The untracked names, a directory without its slash and marked.
    others: Vec<(&'a [u8], bool)>,
}

impl<'a> Listing<'a> {
    /// Every path named, in the index or not.
    pub(crate) fn paths(&self) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.cached.iter().copied().chain(self.others.iter().map(|(path, _)| *path))
    }
}

pub(crate) fn listing(raw: &[u8]) -> Listing<'_> {
    let mut out = Listing { cached: Vec::new(), changed: HashSet::new(), others: Vec::new() };
    for record in raw.split(|b| *b == 0) {
        let [tag, b' ', path @ ..] = record else { continue };
        match tag {
            b'?' => match path.strip_suffix(b"/") {
                Some(dir) => out.others.push((dir, true)),
                None => out.others.push((path, false)),
            },
            b'C' | b'R' => {
                out.changed.insert(path);
            }
            _ => out.cached.push(path),
        }
    }
    out
}

/// Whether `path` is one of `dirs` or inside one.
pub(crate) fn is_below(path: &[u8], dirs: &[Vec<u8>]) -> bool {
    dirs.iter().any(|dir| path.strip_prefix(dir.as_slice()).is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/")))
}

/// `.git` as the file systems of other systems spell it, which git refuses in a tree.
fn is_dot_git(name: &[u8]) -> bool {
    let bare = visible(name);
    [&b".git"[..], b"git~1"].iter().any(|base| {
        let Some(rest) = bare.get(..base.len()).filter(|head| head.eq_ignore_ascii_case(base)).map(|_| &bare[base.len()..]) else {
            return false;
        };
        rest.iter().take_while(|b| **b != b':').all(|b| matches!(b, b'.' | b' '))
    })
}

/// A name without the characters some file systems pass over.
fn visible(name: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(name)
        .chars()
        .filter(|c| !matches!(*c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}'))
        .collect::<String>()
        .into_bytes()
}

/// `.gitmodules` in any spelling, also with a stream name after a `:`.
fn is_dot_gitmodules(name: &[u8]) -> bool {
    let bare = visible(name);
    let name = bare.split(|b| *b == b':').next().unwrap_or_default();
    let end = name.iter().rposition(|b| !matches!(b, b'.' | b' ')).map_or(0, |at| at + 1);
    let name = name[..end].to_ascii_lowercase();
    name == b".gitmodules" || name.starts_with(b"gitmod~") || name.starts_with(b"gi7eba~")
}

/// Whether git would refuse to put the name in a tree.
pub(crate) fn refused(path: &[u8], symlink: bool) -> bool {
    let bad = |part: &[u8]| part.is_empty() || part == b"." || part == b".." || part.split(|b| *b == b'\\').any(is_dot_git);
    let modules = |last: &[u8]| last.split(|b| *b == b'\\').any(is_dot_gitmodules);
    path.split(|b| *b == b'/').any(bad) || (symlink && path.split(|b| *b == b'/').next_back().is_some_and(modules))
}

pub(crate) struct Scanner<'a> {
    pub(crate) tree: &'a Tree,
    pub(crate) work_tree: &'a Path,
    pub(crate) limits: &'a Limits,
    pub(crate) protected: &'a Protected,
    /// What the user's index tracks.
    pub(crate) tracked: &'a HashSet<Vec<u8>>,
    /// The paths the rules of the enclosing repository ignore, none of them tracked.
    pub(crate) ignored: &'a HashSet<Vec<u8>>,
    /// The directories that are recorded on their own.
    pub(crate) below: &'a [Vec<u8>],
    /// The directories under a denied name that are looked into.
    pub(crate) open: &'a HashSet<Vec<u8>>,
    pub(crate) cancel: &'a AtomicBool,
}

impl Scanner<'_> {
    pub(crate) fn plan(&self, listing: &Listing<'_>) -> Result<Plan> {
        let mut plan = Plan { tracked: listing.cached.len(), ..Plan::default() };
        let mut removed: HashSet<&[u8]> = HashSet::new();
        for &path in &listing.cached {
            self.live()?;
            // Another directory of the call records it: it left this one, and nothing is said.
            if is_below(path, self.below) {
                removed.insert(path);
                continue;
            }
            let dropped =
                if self.denied(path) { Some(SkipReason::Excluded) } else { self.ignored.contains(path).then_some(SkipReason::Ignored) };
            if let Some(reason) = dropped {
                removed.insert(path);
                plan.dropped.push(path.to_vec());
                // A file that is gone as well was deleted, whatever hides its name now.
                if self.tree.lookup(path) != Entry::Missing {
                    plan.skipped.push(Skip { path: path.to_vec(), reason, bytes: 0 });
                }
            } else if listing.changed.contains(path) {
                self.changed(path, &mut plan, &mut removed);
            } else if !self.tree.reachable(path) {
                // Git follows a link on the way, so it saw no change.
                removed.insert(path);
            }
        }
        plan.kept = listing.cached.len() - removed.len();
        // One that is not on the disk, as with a sparse checkout, is not a file to record.
        let mut unlisted = self.unlisted(listing);
        unlisted.retain(|path| !matches!(self.tree.lookup(path), Entry::Missing | Entry::Dir));
        if plan.kept + listing.others.len() + unlisted.len() > self.limits.max_files {
            return Err(error::too_large("the project exceeds the file ceiling"));
        }
        for &(path, directory) in &listing.others {
            self.live()?;
            if !self.ignored.contains(path) && !is_below(path, self.below) {
                self.candidate(path, directory, &mut plan);
            }
        }
        for path in unlisted {
            self.live()?;
            if !is_below(path, self.below) {
                self.candidate(path, false, &mut plan);
            }
        }
        plan.refresh.retain(|path| !removed.contains(path.as_slice()));
        plan.remove = listing.cached.iter().filter(|path| removed.contains(*path)).map(|path| path.to_vec()).collect();
        Ok(plan)
    }

    /// The files the user tracks that git did not name here: a rule or the deny list hides them.
    fn unlisted(&self, listing: &Listing<'_>) -> Vec<&[u8]> {
        // The usual case, told without building the set: the index holds every tracked file.
        if listing.cached.iter().filter(|path| self.tracked.contains(**path)).count() == self.tracked.len() {
            return Vec::new();
        }
        let named: HashSet<&[u8]> = listing.paths().collect();
        let mut out: Vec<&[u8]> = self.tracked.iter().map(Vec::as_slice).filter(|path| !named.contains(path)).collect();
        out.sort_unstable();
        out
    }

    fn live(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(error::unavailable("the snapshot was stopped"));
        }
        Ok(())
    }

    fn denied(&self, path: &[u8]) -> bool {
        (denied_unless_open(path, self.open) && !self.tracked.contains(path))
            || self.protected.covers(&self.work_tree.join(OsStr::from_bytes(path)))
    }

    /// A file of the index git sees as changed or gone.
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

    /// A path to add. Git ends the name of a directory with a slash: `directory` says it did.
    fn candidate(&self, path: &[u8], directory: bool, plan: &mut Plan) {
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
            _ if directory => return,
            Entry::Regular { exec, .. } => {
                if exec {
                    "100755"
                } else {
                    "100644"
                }
            }
            Entry::Symlink => "120000",
        };
        // One name git refuses would stop a whole import.
        if refused(path, mode == "120000") {
            return skip(SkipReason::Refused, 0);
        }
        plan.add.push(Candidate { path: path.to_vec(), mode });
    }
}
