//! What of a turn was not covered, by reason, and which left-out paths the turn did not touch. A
//! path left out at both ends for the same reason, with the same [`Stamp`], does not count.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::time::SystemTime;

use crate::diff::{Change, ChangeKind};
use crate::exclude::denied_unless_open;
use crate::limits::{Skip, SkipReason};
use crate::repo::{Captured, Stamp};

const REASONS: [SkipReason; 6] =
    [SkipReason::TooLarge, SkipReason::NestedRepo, SkipReason::Excluded, SkipReason::Unreadable, SkipReason::Ignored, SkipReason::Refused];

/// Counts only: no path and no name. Its [`Display`](fmt::Display) lists what is not zero.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uncovered {
    /// Paths the end snapshot left out that count against the turn, in the order of [`REASONS`].
    pub(super) paths: [usize; REASONS.len()],
    /// Those left out that the turn did not touch.
    pub(super) unchanged: [usize; REASONS.len()],
    /// What the start could not hold (too large, unreadable, a refused name, a repository) and that
    /// the end neither holds nor leaves out.
    pub left_out_gone: usize,
    /// Added files that the start had not looked at, so the turn may not have made them.
    pub added_not_seen_at_start: usize,
    pub repositories_appeared: usize,
    /// Directories where what the user's git tracks or ignores could not be told.
    pub user_git_untold: usize,
    pub ignore_rules_changed: usize,
    pub directories_missed_at_start: usize,
    pub directories_missed_at_end: usize,
    /// Added files git takes for binary; the scan does not read them.
    pub binary_files: u64,
    pub scan_time_cap: bool,
    pub scan_byte_budget: bool,
    pub scan_long_line: bool,
    pub scan_failed: bool,
}

fn at(reason: SkipReason) -> usize {
    match reason {
        SkipReason::TooLarge => 0,
        SkipReason::NestedRepo => 1,
        SkipReason::Excluded => 2,
        SkipReason::Unreadable => 3,
        SkipReason::Ignored => 4,
        SkipReason::Refused => 5,
    }
}

impl Uncovered {
    /// What makes the turn partial.
    pub(crate) fn counted(&self) -> usize {
        self.paths.iter().sum::<usize>()
            + self.left_out_gone
            + self.added_not_seen_at_start
            + self.repositories_appeared
            + self.user_git_untold
            + self.ignore_rules_changed
            + self.directories_missed_at_start
            + self.directories_missed_at_end
    }

    /// The left-out paths that did not count.
    pub fn unchanged(&self) -> usize {
        self.unchanged.iter().sum()
    }

    /// Adds the counts of one directory's snapshots.
    pub(super) fn add(&mut self, other: &Self) {
        self.paths.iter_mut().zip(other.paths).for_each(|(a, b)| *a += b);
        self.unchanged.iter_mut().zip(other.unchanged).for_each(|(a, b)| *a += b);
        self.left_out_gone += other.left_out_gone;
        self.added_not_seen_at_start += other.added_not_seen_at_start;
        self.repositories_appeared += other.repositories_appeared;
        self.user_git_untold += other.user_git_untold;
        self.ignore_rules_changed += other.ignore_rules_changed;
    }
}

impl fmt::Display for Uncovered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (prefix, counts) in [("", &self.paths), ("unchanged_", &self.unchanged)] {
            for (reason, count) in REASONS.iter().zip(counts).filter(|(_, count)| **count > 0) {
                write!(f, " {prefix}{}={count}", reason.as_str())?;
            }
        }
        let number = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
        for (name, count) in [
            ("left_out_gone", number(self.left_out_gone)),
            ("added_not_seen_at_start", number(self.added_not_seen_at_start)),
            ("repositories_appeared", number(self.repositories_appeared)),
            ("user_git_untold", number(self.user_git_untold)),
            ("ignore_rules_changed", number(self.ignore_rules_changed)),
            ("directories_missed_at_start", number(self.directories_missed_at_start)),
            ("directories_missed_at_end", number(self.directories_missed_at_end)),
            ("binary_files", self.binary_files),
            ("scan_time_cap", u64::from(self.scan_time_cap)),
            ("scan_byte_budget", u64::from(self.scan_byte_budget)),
            ("scan_long_line", u64::from(self.scan_long_line)),
            ("scan_failed", u64::from(self.scan_failed)),
        ] {
            if count > 0 {
                write!(f, " {name}={count}")?;
            }
        }
        Ok(())
    }
}

/// The names a snapshot could not hold, for the reasons given.
fn unrecorded<'a>(skips: &'a [Skip], reasons: &'a [SkipReason]) -> impl Iterator<Item = &'a [u8]> {
    skips.iter().filter(move |skip| reasons.contains(&skip.reason)).map(|skip| skip.path.as_slice())
}

fn is_ignore_file(path: &[u8]) -> bool {
    path.split(|b| *b == b'/').next_back() == Some(b".gitignore")
}

/// The directory that holds `path`, empty for one at the top.
fn parent(path: &[u8]) -> &[u8] {
    &path[..path.iter().rposition(|b| *b == b'/').unwrap_or_default()]
}

fn identified(taken: &Captured) -> impl Iterator<Item = (&Skip, Option<Stamp>)> {
    taken.skipped.iter().enumerate().map(|(at, skip)| (skip, taken.stamps.get(at).copied().flatten()))
}

/// The changes the turn made, and how much was left out. A file one snapshot could not hold, or did
/// not look for, was not deleted or created by the turn: its one-sided change is dropped and
/// counted. When what is recorded changed for another reason than the files (a rule, a repository
/// that came or went) the result is counted short.
///
/// `taken` is when the start snapshot began, none when the clock went back since: then every
/// left-out path counts.
pub(crate) fn honest(changes: Vec<Change>, start: &Captured, end: &Captured, taken: Option<SystemTime>) -> (Vec<Change>, Uncovered) {
    let missed = [SkipReason::TooLarge, SkipReason::Unreadable, SkipReason::Refused, SkipReason::NestedRepo];
    let before: HashSet<&[u8]> = unrecorded(&start.skipped, &missed).chain(start.nested.iter().map(Vec::as_slice)).collect();
    // The path itself or a directory above it: as long as the path, not as the list.
    let was_missed =
        |path: &[u8]| before.contains(path) || path.iter().enumerate().any(|(at, b)| *b == b'/' && before.contains(&path[..at]));
    let hidden = [SkipReason::TooLarge, SkipReason::Ignored, SkipReason::Excluded];
    let after: HashSet<&[u8]> = unrecorded(&end.skipped, &hidden).collect();
    let rules_changed = start.rules != end.rules || changes.iter().any(|change| is_ignore_file(&change.path));
    // A linked working tree that appears during the turn counts too: the agent may work there.
    let known: HashSet<&Vec<u8>> = start.nested.iter().collect();
    let mut left = Uncovered {
        repositories_appeared: end.nested.iter().filter(|dir| !known.contains(dir)).count(),
        user_git_untold: usize::from(start.incomplete || end.incomplete),
        ignore_rules_changed: usize::from(rules_changed),
        ..Uncovered::default()
    };
    // What the start left out and could tell apart from a later write.
    let settled: HashMap<&[u8], (SkipReason, Stamp)> = identified(start)
        .filter_map(|(skip, stamp)| {
            let stamp = stamp.filter(|stamp| taken.is_some_and(|at| stamp.settled(at)))?;
            Some((skip.path.as_slice(), (skip.reason, stamp)))
        })
        .collect();
    for (skip, stamp) in identified(end) {
        let same = stamp.is_some_and(|stamp| settled.get(skip.path.as_slice()) == Some(&(skip.reason, stamp)));
        let counts = if same { &mut left.unchanged } else { &mut left.paths };
        counts[at(skip.reason)] += 1;
    }
    // Deleted or moved away: what the turn did to it, or with it, cannot be told. A path a rule
    // covered or the deny list holds is no file the snapshots answer for.
    let there: HashSet<&[u8]> =
        end.skipped.iter().map(|skip| skip.path.as_slice()).chain(changes.iter().map(|change| change.path.as_slice())).collect();
    left.left_out_gone = unrecorded(&start.skipped, &missed).filter(|path| !there.contains(path)).count();
    let kept = changes
        .into_iter()
        .filter(|change| match change.kind {
            ChangeKind::Deleted => !after.contains(change.path.as_slice()),
            // Also one under a denied name that the start did not look into.
            ChangeKind::Added if was_missed(&change.path) || denied_unless_open(parent(&change.path), &start.open) => {
                left.added_not_seen_at_start += 1;
                false
            }
            ChangeKind::Added | ChangeKind::Modified => true,
        })
        .collect();
    (kept, left)
}
