//! One snapshot of one directory: ask git what changed, apply the user's own ignore rules, bring
//! the shadow index up to date, write the tree and keep it under a ref. A shadow repository that is
//! damaged is made anew when no turn needs what it holds.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::outer::{Listed, Outer};
use super::plan::{is_below, listing, Plan, Scanner};
use super::write::{Write, MAX_LISTING};
use super::{Repo, Slot, Stamp};
use crate::error::{self, Result};
use crate::exclude::{denied_unless_open, is_denied, patterns, Protected};
use crate::git::{Git, Held, Lease};
use crate::limits::{Limits, Skip, SkipReason};
use crate::looks::{Look, Looks};
use crate::safefs::{Entry, Tree};
use crate::turns::Baselines;
use crate::walk::{walk, Bounds, Found};

/// The outcome of one snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Captured {
    /// The git tree of the directory.
    pub tree: String,
    pub skipped: Vec<Skip>,
    /// The identity of each of `skipped`, in the same order; none where there is no cheap one.
    pub(crate) stamps: Vec<Option<Stamp>>,
    /// The directories that are repositories of their own, relative to the work tree.
    pub(crate) nested: Vec<Vec<u8>>,
    /// The directories under a denied name that were looked into.
    pub(crate) open: Arc<HashSet<Vec<u8>>>,
    /// How often a rule had come to cover a recorded file when this was taken.
    pub(crate) drops: u64,
    /// Changes when an ignore rule from outside the tree does.
    pub(crate) rules: [u8; 32],
    /// What the user's git tracks or ignores here could not be told.
    pub incomplete: bool,
}

/// What every snapshot of one call shares.
#[derive(Clone)]
pub(crate) struct Context {
    pub(crate) git: Git,
    pub(crate) limits: Arc<Limits>,
    pub(crate) protected: Arc<Protected>,
    pub(crate) looks: Arc<Looks>,
    /// The user's home directory, canonical.
    pub(crate) home: Option<PathBuf>,
    /// Where a file that a rule comes to cover is forgotten too.
    pub(crate) baselines: Arc<Baselines>,
    /// What a check for damage may take, none when there is time for all of it.
    pub(crate) check_within: Option<Duration>,
}

/// The most levels of directories looked through.
const MAX_DEPTH: usize = 64;
const MAX_REPOSITORIES: usize = 1024;

/// Set when the call is dropped, so that work on a blocking thread ends too.
pub(crate) struct Cancel(pub(crate) Arc<AtomicBool>);

impl Cancel {
    pub(crate) fn new() -> Self {
        Self(Arc::default())
    }
}

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Whether a failure is one a second try, or a new shadow repository, may mend: not a cap that was
/// hit and not a refusal.
pub(super) fn mendable(err: &error::Error) -> bool {
    matches!(err.code(), Code::Unavailable | Code::Internal)
}

/// What one call of [`Repo::capture`] was asked for.
struct Asked<'a> {
    tree: &'a Arc<Tree>,
    id: &'a str,
    slot: Slot,
    below: Arc<[Vec<u8>]>,
}

/// What is known before the plan is made.
struct Known {
    raw: Arc<Vec<u8>>,
    listed: Listed,
    ignored: HashSet<Vec<u8>>,
    below: Arc<[Vec<u8>]>,
}

/// The directories `ls-files` could not open, from its warnings.
fn unopened(warnings: &[u8]) -> impl Iterator<Item = &[u8]> {
    warnings.split(|b| *b == b'\n').filter_map(|line| {
        let rest = line.strip_prefix(b"warning: could not open directory '")?;
        let end = rest.windows(3).rposition(|at| at == b"': ")?;
        Some(rest[..end].strip_suffix(b"/").unwrap_or(&rest[..end]))
    })
}

/// Notes each directory `ls-files` warned it could not open. Only a skip of that very path says
/// that it is noted: neither a file beside it whose name begins the same nor one inside it stands
/// for the directory.
pub(crate) fn note_unopened(warnings: &[u8], open: &HashSet<Vec<u8>>, skipped: &mut Vec<Skip>) {
    for dir in unopened(warnings) {
        if !denied_unless_open(dir, open) && !skipped.iter().any(|skip| skip.path == dir) {
            skipped.push(Skip { path: dir.to_vec(), reason: SkipReason::Unreadable, bytes: 0 });
        }
    }
}

impl Repo {
    /// Records the work tree and keeps the tree under `id`/`slot`. The directories `below`, which
    /// are recorded on their own, are left out.
    #[cfg(test)]
    pub(crate) async fn capture(self: &Arc<Self>, context: &Context, id: &str, slot: Slot, below: &[Vec<u8>]) -> Result<Captured> {
        let lease = self.lock().await?;
        self.capture_locked(context, &lease, id, slot, below).await
    }

    /// The snapshot, for a caller that has the repository to itself.
    pub(crate) async fn capture_locked(
        self: &Arc<Self>,
        context: &Context,
        lease: &Lease,
        id: &str,
        slot: Slot,
        below: &[Vec<u8>],
    ) -> Result<Captured> {
        if context.protected.blind(&self.work_tree) {
            return Err(error::unavailable("the links of the home directory cannot be read"));
        }
        // Checked where it is used: the directory may have become a link since it was named.
        let root = self.work_tree.clone();
        let tree = context.looks.run(Look::Read, &self.work_tree, move || {
            let tree = Tree::open(&root).map_err(|err| error::io("open the project", &err))?;
            if tree.is_at(&root) {
                Ok(Arc::new(tree))
            } else {
                Err(moved())
            }
        });
        let tree = tree.await??;
        // And git starts in the directory that was checked, whatever its path leads to by then.
        let mut context = context.clone();
        context.git.held = tree.held_path().map(|at| Held { work_tree: self.work_tree.clone(), at });
        // Only the start of a turn may replace a shadow repository, and only when no other turn
        // holds a snapshot in it.
        let replaceable = || slot == Slot::Before && self.holds.load(Ordering::Acquire) <= 1;
        self.unsettled();
        let left = context.check_within.is_none() && self.unchecked.load(Ordering::Acquire);
        if (self.suspect.load(Ordering::Acquire) || left) && replaceable() {
            if self.found_damaged(&context, lease).await {
                self.discard_off(lease).await?;
            }
            self.suspect.store(false, Ordering::Release);
        }
        let asked = Asked { tree: &tree, id, slot, below: below.into() };
        let mut result = self.attempt(&context, lease, &asked).await;
        // A path may have changed its type under the scan, so it is tried again. The shadow is
        // made anew only when it is damaged by itself: a project that changes much is not.
        for last in [false, true] {
            if !result.as_ref().is_err_and(mendable) {
                break;
            }
            self.forget_tree();
            if last && replaceable() && self.found_damaged(&context, lease).await {
                self.discard_off(lease).await?;
            }
            result = self.attempt(&context, lease, &asked).await;
        }
        if result.is_ok() {
            self.settled();
        }
        self.judge(result)
    }

    async fn attempt(self: &Arc<Self>, context: &Context, lease: &Lease, asked: &Asked<'_>) -> Result<Captured> {
        let Asked { tree, id, slot, ref below } = *asked;
        self.ensure(&context.git, lease).await?;
        let cancel = Cancel::new();
        // What the user's git tracks decides which denied directories are looked into. Nothing
        // inside the work tree is read for it.
        let outer = Outer::read(context, lease, &self.git_dir, &self.work_tree, &self.index_cache).await?;
        let mut listed = outer.listed.clone();
        let mut incomplete = outer.incomplete;
        // Before git reads the tree: what would hold it is refused here.
        let found = self.walk(context, tree, below, &listed.open, &cancel).await?;
        // A directory the rules ignore by itself holds nothing untracked that would be recorded,
        // so it is not listed: that would cost as much as it is large.
        // git refuses to be asked about a path beyond a link.
        let (probe, open) = (Arc::clone(tree), Arc::clone(&listed.open));
        let are_dirs = move || open.iter().filter(|dir| probe.lookup(dir) == Entry::Dir).cloned().collect::<Vec<_>>();
        let dirs = context.looks.run(Look::Read, &self.work_tree, are_dirs).await?;
        let dirs: Vec<&[u8]> = dirs.iter().map(Vec::as_slice).collect();
        let shut = outer.check(context, lease, &dirs).await?;
        if !shut.is_empty() {
            listed.open = Arc::new(listed.open.difference(&shut).cloned().collect());
        }
        let (raw, warnings) = self.list(context, lease, below, &listed.open).await?;
        let raw = Arc::new(raw);
        let (probe, names) = (Arc::clone(tree), Arc::clone(&raw));
        let reach = move || listing(&names).paths().map(|path| probe.reachable(path)).collect::<Vec<bool>>();
        let reachable = context.looks.run(Look::Read, &self.work_tree, reach).await?;
        let (ignored, untracked) = {
            let names = listing(&raw);
            let asked: Vec<&[u8]> = names
                .paths()
                .zip(reachable)
                .filter_map(|(path, reachable)| reachable.then_some(path))
                .filter(|path| !listed.tracked.contains(*path) && !denied_unless_open(path, &listed.open))
                .filter(|path| !is_below(path, below))
                .collect();
            let ignored = outer.check(context, lease, &asked).await?;
            let untracked = asked.iter().filter(|path| is_denied(path) && !ignored.contains(**path)).count();
            (ignored, untracked)
        };
        // Too many of them, as when a build writes beside tracked files: they stay out.
        let over = untracked > context.limits.max_denied_files;
        if over {
            listed.open = Arc::default();
            incomplete = true;
        }
        let open = Arc::clone(&listed.open);
        // What leaves only because there are too many is no secret a rule covers.
        let crowded: HashSet<Vec<u8>> = if over {
            listing(&raw).paths().filter(|path| is_denied(path) && !ignored.contains(*path)).map(<[u8]>::to_vec).collect()
        } else {
            HashSet::new()
        };
        let known = Known { raw, listed, ignored, below: Arc::clone(below) };
        let mut plan = self.plan(context, tree, known, &cancel).await?;
        let mut skipped = std::mem::take(&mut plan.skipped);
        let mut dropped = std::mem::take(&mut plan.dropped);
        dropped.retain(|path| !crowded.contains(path));
        self.cover(context, &dropped)?;
        let write = Write { context, lease, tree, id, slot };
        let (written, lost) = self.write(write, plan, &cancel).await?;
        skipped.extend(lost);
        note_unopened(&warnings, &open, &mut skipped);
        *self.last_tree.lock().unwrap_or_else(PoisonError::into_inner) = Some(written.clone());
        // A walk that its bound cut short (a very large ignored directory) does not make the snapshot
        // incomplete: git names the repositories it meets itself.
        let linked: HashSet<&[u8]> = found.repositories.iter().filter(|r| r.linked).map(|r| r.path.as_slice()).collect();
        skipped.retain(|skip| !(skip.reason == SkipReason::NestedRepo && linked.contains(skip.path.as_slice())));
        let nested = found.repositories.into_iter().map(|repository| repository.path).collect();
        let (skipped, stamps) = self.stamps(context, tree, skipped, &cancel).await?;
        let drops = self.drops.load(Ordering::Acquire);
        Ok(Captured { tree: written, skipped, stamps, nested, open, drops, rules: outer.hash, incomplete })
    }

    /// Stats what was left out, off the async threads: one `lstat` each, and no read.
    async fn stamps(
        &self,
        context: &Context,
        tree: &Arc<Tree>,
        skipped: Vec<Skip>,
        cancel: &Cancel,
    ) -> Result<(Vec<Skip>, Vec<Option<Stamp>>)> {
        if skipped.is_empty() {
            return Ok((skipped, Vec::new()));
        }
        let (tree, cancel) = (Arc::clone(tree), Arc::clone(&cancel.0));
        let job = context.looks.run(Look::Read, &self.work_tree, move || {
            let stamp = |skip: &Skip| (!cancel.load(Ordering::Relaxed)).then(|| tree.stamp(&skip.path)).flatten();
            let stamps = skipped.iter().map(stamp).collect();
            (skipped, stamps)
        });
        job.await
    }

    /// Before files that a rule came to cover leave the index: marks that their content must be
    /// pruned, also if this process ends first, and forgets what is held of them in memory.
    fn cover(&self, context: &Context, dropped: &[Vec<u8>]) -> Result<()> {
        if dropped.is_empty() {
            return Ok(());
        }
        self.mark_prune_due()?;
        // Counted first: a baseline read before this is not stored after it.
        self.drops.fetch_add(1, Ordering::AcqRel);
        let paths = dropped.iter().map(|path| self.work_tree.join(Path::new(OsStr::from_bytes(path))));
        context.baselines.forget(&paths.collect::<Vec<_>>());
        Ok(())
    }

    /// Passes `result` on, and marks the repository when its failure may come of damage, so that the
    /// next start of a turn looks at it.
    pub(crate) fn judge<T>(&self, result: Result<T>) -> Result<T> {
        if result.as_ref().is_err_and(mendable) {
            self.suspect.store(true, Ordering::Release);
        }
        result
    }

    /// Packs what the refs and the index reach and removes the rest. Says whether it did.
    pub(crate) async fn collect_garbage(&self, context: &Context, lease: &Lease) -> Result<bool> {
        let Some(lock) = self.removal_lock()? else { return Ok(false) };
        context.git.run_holding(self.target(lease), "repack", &["-adq"], lock.share()?).await?;
        context.git.run_holding(self.target(lease), "prune", &["--expire=now"], lock.share()?).await?;
        Ok(true)
    }

    async fn walk(
        &self,
        context: &Context,
        tree: &Arc<Tree>,
        below: &Arc<[Vec<u8>]>,
        open: &Arc<HashSet<Vec<u8>>>,
        cancel: &Cancel,
    ) -> Result<Found> {
        let (tree, cancel, root) = (Arc::clone(tree), Arc::clone(&cancel.0), self.work_tree.clone());
        let (protected, below, open) = (Arc::clone(&context.protected), Arc::clone(below), Arc::clone(open));
        let entries = context.limits.max_files.saturating_mul(2);
        let bounds = Bounds { entries, depth: MAX_DEPTH, repositories: MAX_REPOSITORIES, refuse_special: true };
        let job = context.looks.run(Look::Read, &self.work_tree, move || {
            let prune = |dir: &[u8]| {
                denied_unless_open(dir, &open) || is_below(dir, &below) || protected.hides(&root, &root.join(OsStr::from_bytes(dir)))
            };
            walk(&tree, &root, &prune, bounds, &cancel)
        });
        job.await?
    }

    async fn list(&self, context: &Context, lease: &Lease, below: &[Vec<u8>], open: &HashSet<Vec<u8>>) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut patterns = patterns(&context.limits.extra_excludes, below, open);
        patterns.extend(context.protected.patterns(&self.work_tree));
        let flags = ["-z", "-t", "--cached", "--others", "--modified", "--deleted", "--exclude-standard"];
        let mut args: Vec<&OsStr> = flags.iter().map(OsStr::new).collect();
        for pattern in &patterns {
            args.push(OsStr::new("-x"));
            args.push(pattern);
        }
        context.git.output_noting(self.target(lease), "ls-files", &args, MAX_LISTING).await
    }

    async fn plan(&self, context: &Context, tree: &Arc<Tree>, known: Known, cancel: &Cancel) -> Result<Plan> {
        let looks = Arc::clone(&context.looks);
        let (tree, cancel, context, work_tree) = (Arc::clone(tree), Arc::clone(&cancel.0), context.clone(), self.work_tree.clone());
        let job = looks.run(Look::Read, &self.work_tree, move || {
            let scanner = Scanner {
                tree: &tree,
                work_tree: &work_tree,
                limits: &context.limits,
                protected: &context.protected,
                tracked: &known.listed.tracked,
                ignored: &known.ignored,
                below: &known.below,
                open: &known.listed.open,
                cancel: &cancel,
            };
            scanner.plan(&listing(&known.raw))
        });
        job.await?
    }
}

fn moved() -> error::Error {
    error::unavailable("the project moved")
}
