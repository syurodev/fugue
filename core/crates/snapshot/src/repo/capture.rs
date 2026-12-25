//! One snapshot of one directory: ask git what changed, bring the shadow index up to date, write
//! the tree and keep it under a ref.

use std::ffi::OsStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

use super::import::{fast_import, Import};
use super::plan::{Candidate, Plan, Scanner};
use super::{Repo, Slot, IMPORT_REF};
use crate::error::{self, Result};
use crate::exclude::{patterns, Protected};
use crate::git::{within, Git, Lease};
use crate::limits::{Limits, Skip, SkipReason};
use crate::safefs::Tree;

/// The outcome of one snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    /// The git tree of the directory.
    pub tree: String,
    pub skipped: Vec<Skip>,
}

/// What every snapshot of one call shares.
#[derive(Clone)]
pub(crate) struct Context {
    pub(crate) git: Git,
    pub(crate) limits: Arc<Limits>,
    pub(crate) protected: Arc<Protected>,
}

/// The bound of a listing: far above what the file ceiling allows.
const MAX_LISTING: usize = 256 << 20;
/// From this many new files on, a cold or a large capture streams them into one pack.
const IMPORT_COLD: usize = 256;
const IMPORT_INCREMENTAL: usize = 2000;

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

pub(crate) fn imports(tracked: usize, new: usize) -> bool {
    new >= IMPORT_COLD && (tracked == 0 || new >= IMPORT_INCREMENTAL || new > tracked)
}

fn nul_joined<'a>(paths: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    for path in paths {
        out.extend_from_slice(path);
        out.push(0);
    }
    out
}

fn oid(raw: &[u8]) -> Result<String> {
    let text = String::from_utf8_lossy(raw).trim().to_owned();
    let plain = matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit());
    plain.then_some(text).ok_or_else(|| error::internal("git returned no tree hash"))
}

impl Repo {
    /// Records the work tree and keeps the tree under `id`/`slot`.
    pub(crate) async fn capture(self: &Arc<Self>, context: &Context, id: &str, slot: Slot) -> Result<Captured> {
        let lease = self.lock().await?;
        self.ensure(&context.git, &lease).await?;
        let cancel = Cancel::new();
        let listing = self.list(context, &lease).await?;
        let tree = Arc::new(Tree::open(&self.work_tree).map_err(|err| error::io("open the project", &err))?);
        let plan = self.plan(context, &tree, listing, &cancel).await?;
        let mut skipped = plan.skipped;
        let plan = Plan { skipped: Vec::new(), ..plan };
        let written = if imports(plan.tracked, plan.add.len()) {
            self.import(context, &lease, &tree, plan, id, slot, &cancel).await?
        } else {
            self.update(context, &lease, &tree, plan, id, slot).await?
        };
        skipped.extend(written.skipped);
        *self.last_tree.lock().unwrap_or_else(PoisonError::into_inner) = Some(written.tree.clone());
        Ok(Captured { tree: written.tree, skipped })
    }

    async fn list(&self, context: &Context, lease: &Lease) -> Result<Vec<u8>> {
        let below = context.protected.below(&self.work_tree);
        let patterns = patterns(&context.limits.extra_excludes, &below);
        let flags = ["-z", "-t", "--cached", "--others", "--modified", "--deleted", "--exclude-standard"];
        let mut args: Vec<&OsStr> = flags.iter().map(OsStr::new).collect();
        for pattern in &patterns {
            args.push(OsStr::new("-x"));
            args.push(pattern);
        }
        context.git.output(self.target(lease), "ls-files", &args, None, MAX_LISTING).await
    }

    async fn plan(&self, context: &Context, tree: &Arc<Tree>, listing: Vec<u8>, cancel: &Cancel) -> Result<Plan> {
        let (tree, cancel, context, work_tree) = (Arc::clone(tree), Arc::clone(&cancel.0), context.clone(), self.work_tree.clone());
        let job = tokio::task::spawn_blocking(move || {
            let scanner =
                Scanner { tree: &tree, work_tree: &work_tree, limits: &context.limits, protected: &context.protected, cancel: &cancel };
            scanner.plan(&listing)
        });
        job.await.map_err(|_| error::internal("the scan of the project stopped"))?
    }

    async fn index(&self, context: &Context, lease: &Lease, mode: &[&str], paths: Vec<u8>) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        self.forget_tree();
        let mut args = vec!["-z"];
        args.extend_from_slice(mode);
        args.push("--stdin");
        context.git.run(self.target(lease), "update-index", &args, Some(&paths), 1 << 20).await.map(drop)
    }

    async fn write_tree(&self, context: &Context, lease: &Lease) -> Result<String> {
        oid(&context.git.run(self.target(lease), "write-tree", &[], None, 1024).await?)
    }

    /// The few changes of an ordinary turn, through `update-index`.
    async fn update(&self, context: &Context, lease: &Lease, tree: &Arc<Tree>, plan: Plan, id: &str, slot: Slot) -> Result<Captured> {
        // `update-index` stops at a file it cannot open, so those are left out here.
        let (readable, skipped) = readable(tree, plan.add).await?;
        self.index(context, lease, &["--force-remove"], nul_joined(plan.remove.iter().map(Vec::as_slice))).await?;
        let changed = plan.refresh.iter().map(Vec::as_slice).chain(readable.iter().map(|new| new.path.as_slice()));
        self.index(context, lease, &["--add", "--remove"], nul_joined(changed)).await?;
        let known = self.last_tree.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let written = match known {
            Some(tree) => tree,
            None => self.write_tree(context, lease).await?,
        };
        self.write_ref(id, slot, &written)?;
        Ok(Captured { tree: written, skipped })
    }

    /// Many new files at once: `fast-import` writes them into one pack.
    #[allow(clippy::too_many_arguments)]
    async fn import(
        &self,
        context: &Context,
        lease: &Lease,
        tree: &Arc<Tree>,
        plan: Plan,
        id: &str,
        slot: Slot,
        cancel: &Cancel,
    ) -> Result<Captured> {
        self.index(context, lease, &["--force-remove"], nul_joined(plan.remove.iter().map(Vec::as_slice))).await?;
        self.index(context, lease, &["--add", "--remove"], nul_joined(plan.refresh.iter().map(Vec::as_slice))).await?;
        let base = if plan.kept > 0 { Some(self.write_tree(context, lease).await?) } else { None };
        self.forget_tree();
        let import = Import { repo: self, context, lease, tree, cancel: &cancel.0 };
        let skipped = within(context.git.timeout, "git fast-import", fast_import(import, base.as_deref(), plan.add)).await?;
        let spec = format!("{IMPORT_REF}^{{tree}}");
        let written = oid(&context.git.run(self.target(lease), "rev-parse", &["--verify", &spec], None, 1024).await?)?;
        self.write_ref(id, slot, &written)?;
        super::remove_if_there(&self.git_dir.join(IMPORT_REF))?;
        // `-m` keeps what the index knows of the files it already held, so only new ones are read.
        let read: &[&str] = if plan.kept > 0 { &["-m", &written] } else { &[&written] };
        context.git.run(self.target(lease), "read-tree", read, None, 1024).await?;
        context.git.run(self.target(lease), "update-index", &["-q", "--refresh"], None, 1 << 20).await?;
        Ok(Captured { tree: written, skipped })
    }
}

/// The new files that can be opened, and the others as skipped.
async fn readable(tree: &Arc<Tree>, add: Vec<Candidate>) -> Result<(Vec<Candidate>, Vec<Skip>)> {
    if add.is_empty() {
        return Ok((add, Vec::new()));
    }
    let tree = Arc::clone(tree);
    let job = tokio::task::spawn_blocking(move || {
        let (kept, lost): (Vec<_>, Vec<_>) = add.into_iter().partition(|new| new.mode == "120000" || tree.open_regular(&new.path).is_ok());
        let skipped = lost.into_iter().map(|new| Skip { path: new.path, reason: SkipReason::Unreadable, bytes: 0 }).collect();
        (kept, skipped)
    });
    job.await.map_err(|_| error::internal("the scan of the project stopped"))
}
