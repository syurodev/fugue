//! One snapshot of one directory: ask git what changed, apply the user's own ignore rules, bring
//! the shadow index up to date, write the tree and keep it under a ref. A shadow repository that is
//! damaged is made anew when no turn needs what it holds.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

use fugue_platform::errcode::Code;

use super::outer::Outer;
use super::plan::{listing, Plan, Scanner};
use super::write::{Write, MAX_LISTING};
use super::{Repo, Slot};
use crate::error::{self, Result};
use crate::exclude::{is_denied, patterns, Protected};
use crate::git::{Git, Lease};
use crate::limits::{Limits, Skip, SkipReason};
use crate::safefs::Tree;
use crate::walk::{walk, Bounds, Found};

/// The outcome of one snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Captured {
    /// The git tree of the directory.
    pub tree: String,
    pub skipped: Vec<Skip>,
    /// The directories that are repositories of their own, relative to the work tree.
    pub(crate) nested: Vec<Vec<u8>>,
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
    /// The user's home directory, canonical.
    pub(crate) home: Option<PathBuf>,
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
fn mendable(err: &error::Error) -> bool {
    matches!(err.code(), Code::Unavailable | Code::Internal)
}

/// The directories `ls-files` could not open, from its warnings.
fn unopened(warnings: &[u8]) -> impl Iterator<Item = &[u8]> {
    warnings.split(|b| *b == b'\n').filter_map(|line| {
        let rest = line.strip_prefix(b"warning: could not open directory '")?;
        let end = rest.windows(3).rposition(|at| at == b"': ")?;
        Some(rest[..end].strip_suffix(b"/").unwrap_or(&rest[..end]))
    })
}

impl Repo {
    /// Records the work tree and keeps the tree under `id`/`slot`.
    pub(crate) async fn capture(self: &Arc<Self>, context: &Context, id: &str, slot: Slot) -> Result<Captured> {
        let lease = self.lock().await?;
        // Checked where it is used: the directory may have become a link since it was named.
        if std::fs::canonicalize(&self.work_tree).ok().as_ref() != Some(&self.work_tree) {
            return Err(error::unavailable("the project moved"));
        }
        let tree = Arc::new(Tree::open(&self.work_tree).map_err(|err| error::io("open the project", &err))?);
        // Only the start of a turn may replace a shadow repository, and only when no other turn
        // holds a snapshot in it.
        let replaceable = || slot == Slot::Before && self.holds.load(Ordering::Acquire) <= 1;
        self.unsettled();
        if self.suspect.load(Ordering::Acquire) && replaceable() {
            self.discard()?;
        }
        let mut result = self.attempt(context, &lease, &tree, id, slot).await;
        if result.as_ref().is_err_and(mendable) {
            // A path may have changed its type under the scan.
            self.forget_tree();
            result = self.attempt(context, &lease, &tree, id, slot).await;
        }
        if result.as_ref().is_err_and(mendable) && replaceable() {
            self.discard()?;
            result = self.attempt(context, &lease, &tree, id, slot).await;
        }
        if result.is_ok() {
            self.settled();
        }
        self.judge(result)
    }

    async fn attempt(self: &Arc<Self>, context: &Context, lease: &Lease, tree: &Arc<Tree>, id: &str, slot: Slot) -> Result<Captured> {
        self.ensure(&context.git, lease).await?;
        let cancel = Cancel::new();
        // Before git runs: what would hold it is refused here.
        let found = self.walk(context, tree, &cancel).await?;
        let outer = Outer::read(context, lease, &self.git_dir, &self.work_tree, &self.index_cache).await?;
        let (raw, warnings) = self.list(context, lease).await?;
        let ignored = {
            let listed = listing(&raw);
            let asked: Vec<&[u8]> = listed
                .paths()
                .filter(|path| !outer.tracked.contains(*path) && !is_denied(path) && tree.reachable(path))
                .collect();
            outer.check(context, lease, &asked).await?
        };
        let (plan, ignored_entries) = self.plan(context, tree, raw, Arc::clone(&outer.tracked), ignored, &cancel).await?;
        let mut skipped = plan.skipped;
        let plan = Plan { skipped: Vec::new(), ..plan };
        let write = Write { context, lease, tree, id, slot };
        let (written, lost) = self.write(write, plan, &cancel).await?;
        skipped.extend(lost);
        for dir in unopened(&warnings) {
            let known = |skip: &Skip| skip.path.starts_with(dir);
            if !is_denied(dir) && !skipped.iter().any(known) {
                skipped.push(Skip { path: dir.to_vec(), reason: SkipReason::Unreadable, bytes: 0 });
            }
        }
        *self.last_tree.lock().unwrap_or_else(PoisonError::into_inner) = Some(written.clone());
        if ignored_entries {
            // What the files held must not stay in the shadow. A failure is left to the next
            // clean-up.
            let _ = self.collect_garbage(context, lease).await;
        }
        let nested = found.repositories.into_iter().map(|repository| repository.path).collect();
        Ok(Captured { tree: written, skipped, nested, rules: outer.hash, incomplete: outer.incomplete || found.truncated })
    }

    /// Passes `result` on, and marks the repository when its failure may come of damage, so that the
    /// next start of a turn replaces it.
    pub(crate) fn judge<T>(&self, result: Result<T>) -> Result<T> {
        if result.as_ref().is_err_and(mendable) {
            self.suspect.store(true, Ordering::Release);
        }
        result
    }

    /// Packs what the refs and the index reach and removes the rest.
    pub(crate) async fn collect_garbage(&self, context: &Context, lease: &Lease) -> Result<()> {
        let Some(lock) = self.removal_lock()? else { return Ok(()) };
        context.git.run_holding(self.target(lease), "repack", &["-adq"], lock.share()?).await?;
        context.git.run_holding(self.target(lease), "prune", &["--expire=now"], lock.share()?).await
    }

    async fn walk(&self, context: &Context, tree: &Arc<Tree>, cancel: &Cancel) -> Result<Found> {
        let (tree, cancel, root) = (Arc::clone(tree), Arc::clone(&cancel.0), self.work_tree.clone());
        let protected = Arc::clone(&context.protected);
        let bounds = Bounds { entries: context.limits.max_files.saturating_mul(2), depth: MAX_DEPTH, repositories: MAX_REPOSITORIES };
        let job = tokio::task::spawn_blocking(move || {
            let prune = |dir: &[u8]| is_denied(dir) || protected.covers(&root.join(OsStr::from_bytes(dir)));
            walk(&tree, &root, &prune, bounds, &cancel)
        });
        job.await.map_err(|_| error::internal("the scan of the project stopped"))?
    }

    async fn list(&self, context: &Context, lease: &Lease) -> Result<(Vec<u8>, Vec<u8>)> {
        let below = context.protected.below(&self.work_tree);
        let patterns = patterns(&context.limits.extra_excludes, &below);
        let flags = ["-z", "-t", "--cached", "--others", "--modified", "--deleted", "--exclude-standard"];
        let mut args: Vec<&OsStr> = flags.iter().map(OsStr::new).collect();
        for pattern in &patterns {
            args.push(OsStr::new("-x"));
            args.push(pattern);
        }
        context.git.output_noting(self.target(lease), "ls-files", &args, MAX_LISTING).await
    }

    /// The plan, and whether it drops an entry because it is now ignored.
    async fn plan(
        &self,
        context: &Context,
        tree: &Arc<Tree>,
        raw: Vec<u8>,
        tracked: super::outer::Tracked,
        ignored: HashSet<Vec<u8>>,
        cancel: &Cancel,
    ) -> Result<(Plan, bool)> {
        let (tree, cancel, context, work_tree) = (Arc::clone(tree), Arc::clone(&cancel.0), context.clone(), self.work_tree.clone());
        let job = tokio::task::spawn_blocking(move || {
            let scanner = Scanner {
                tree: &tree,
                work_tree: &work_tree,
                limits: &context.limits,
                protected: &context.protected,
                tracked: &tracked,
                ignored: &ignored,
                cancel: &cancel,
            };
            let plan = scanner.plan(&listing(&raw))?;
            let dropped = plan.skipped.iter().any(|skip| skip.reason == SkipReason::Ignored);
            Ok((plan, dropped))
        });
        job.await.map_err(|_| error::internal("the scan of the project stopped"))?
    }
}
