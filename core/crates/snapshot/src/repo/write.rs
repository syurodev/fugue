//! Writing what the plan found: into the index with `update-index`, or, for many new files, as one
//! pack with `fast-import`. Then the tree and its ref.

use std::collections::HashSet;
use std::sync::{Arc, PoisonError};

use super::capture::{mendable, Cancel, Context};
use super::import::{fast_import, Import};
use super::plan::{Candidate, Plan};
use super::{remove_if_there, Repo, Slot, IMPORT_REF};
use crate::error::{self, Result};
use crate::git::{within, Lease};
use crate::limits::{Skip, SkipReason};
use crate::safefs::{Entry, Tree};

/// From this many new files on, a cold or a large capture streams them into one pack.
const IMPORT_COLD: usize = 256;
const IMPORT_INCREMENTAL: usize = 2000;
/// The bound of a listing: far above what the file ceiling allows.
pub(super) const MAX_LISTING: usize = 256 << 20;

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

/// The new files that can be opened and are still within `max` bytes, and the others as skipped.
pub(crate) async fn readable(tree: &Arc<Tree>, add: Vec<Candidate>, max: u64) -> Result<(Vec<Candidate>, Vec<Skip>)> {
    if add.is_empty() {
        return Ok((add, Vec::new()));
    }
    let tree = Arc::clone(tree);
    let job = tokio::task::spawn_blocking(move || {
        let (mut kept, mut skipped) = (Vec::with_capacity(add.len()), Vec::new());
        for new in add {
            let size = match new.mode {
                "120000" => Ok(0),
                // Looked at again: it may have grown since the plan was made.
                _ => tree.open_regular(&new.path).and_then(|file| file.metadata()).map(|meta| meta.len()),
            };
            match size {
                Ok(size) if size <= max => kept.push(new),
                Ok(size) => skipped.push(Skip { path: new.path, reason: SkipReason::TooLarge, bytes: size }),
                Err(_) => skipped.push(Skip { path: new.path, reason: SkipReason::Unreadable, bytes: 0 }),
            }
        }
        (kept, skipped)
    });
    job.await.map_err(|_| error::internal("the scan of the project stopped"))
}

/// The tracked files to read again that are still within `max` bytes, and those that grew over it
/// since the plan was made.
async fn not_grown(tree: &Arc<Tree>, refresh: Vec<Vec<u8>>, max: u64) -> Result<(Vec<Vec<u8>>, Vec<Skip>)> {
    if refresh.is_empty() {
        return Ok((refresh, Vec::new()));
    }
    let tree = Arc::clone(tree);
    let job = tokio::task::spawn_blocking(move || {
        let (mut kept, mut grown) = (Vec::with_capacity(refresh.len()), Vec::new());
        for path in refresh {
            match tree.lookup(&path) {
                Entry::Regular { size, .. } if size > max => grown.push(Skip { path, reason: SkipReason::TooLarge, bytes: size }),
                _ => kept.push(path),
            }
        }
        (kept, grown)
    });
    job.await.map_err(|_| error::internal("the scan of the project stopped"))
}

/// What one write needs.
#[derive(Clone, Copy)]
pub(super) struct Write<'a> {
    pub(super) context: &'a Context,
    pub(super) lease: &'a Lease,
    pub(super) tree: &'a Arc<Tree>,
    pub(super) id: &'a str,
    pub(super) slot: Slot,
}

impl Repo {
    pub(super) async fn index(&self, context: &Context, lease: &Lease, mode: &[&str], paths: Vec<u8>) -> Result<()> {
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

    /// Applies the plan and returns the tree, with what could not be written after all.
    pub(super) async fn write(&self, write: Write<'_>, plan: Plan, cancel: &Cancel) -> Result<(String, Vec<Skip>)> {
        if imports(plan.tracked, plan.add.len()) {
            self.import(write, plan, cancel).await
        } else {
            self.update(write, plan).await
        }
    }

    /// Drops from the index what the plan removes, and reads again what is tracked and changed.
    /// Returns what is to read and what grew too large, which leaves the index as well.
    async fn changed(&self, write: Write<'_>, plan: &mut Plan) -> Result<(Vec<Vec<u8>>, Vec<Skip>)> {
        let Write { context, lease, tree, .. } = write;
        self.index(context, lease, &["--force-remove"], nul_joined(plan.remove.iter().map(Vec::as_slice))).await?;
        let (refresh, grown) = not_grown(tree, std::mem::take(&mut plan.refresh), context.limits.max_file_bytes).await?;
        self.index(context, lease, &["--force-remove"], nul_joined(grown.iter().map(|skip| skip.path.as_slice()))).await?;
        Ok((refresh, grown))
    }

    /// The few changes of an ordinary turn, through `update-index`.
    async fn update(&self, write: Write<'_>, mut plan: Plan) -> Result<(String, Vec<Skip>)> {
        let (refresh, mut skipped) = self.changed(write, &mut plan).await?;
        let Write { context, lease, tree, id, slot } = write;
        // `update-index` stops at a file it cannot open, so those are left out here.
        let (readable, lost) = readable(tree, plan.add, context.limits.max_file_bytes).await?;
        skipped.extend(lost);
        let changed = refresh.iter().map(Vec::as_slice).chain(readable.iter().map(|new| new.path.as_slice()));
        self.index(context, lease, &["--add", "--remove"], nul_joined(changed)).await?;
        if !readable.is_empty() {
            skipped.extend(self.left_out(context, lease, readable).await?);
        }
        let known = self.last_tree.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let written = match known {
            Some(tree) => tree,
            None => self.write_tree(context, lease).await?,
        };
        self.write_ref(id, slot, &written)?;
        Ok((written, skipped))
    }

    /// `update-index` passes over some names with a warning and a success: what was asked for is
    /// compared with what the index holds.
    async fn left_out(&self, context: &Context, lease: &Lease, asked: Vec<Candidate>) -> Result<Vec<Skip>> {
        let held = context.git.run(self.target(lease), "ls-files", &["-z", "--cached"], None, MAX_LISTING).await?;
        let held: HashSet<&[u8]> = held.split(|b| *b == 0).collect();
        let lost = asked.into_iter().filter(|new| !held.contains(new.path.as_slice()));
        Ok(lost.map(|new| Skip { path: new.path, reason: SkipReason::Refused, bytes: 0 }).collect())
    }

    /// Many new files at once: `fast-import` writes them into one pack.
    async fn import(&self, write: Write<'_>, mut plan: Plan, cancel: &Cancel) -> Result<(String, Vec<Skip>)> {
        let (refresh, mut skipped) = self.changed(write, &mut plan).await?;
        let Write { context, lease, tree, id, slot } = write;
        self.index(context, lease, &["--add", "--remove"], nul_joined(refresh.iter().map(Vec::as_slice))).await?;
        let base = if plan.kept > 0 { Some(self.write_tree(context, lease).await?) } else { None };
        self.forget_tree();
        let import = Import { repo: self, context, lease, tree, cancel: &cancel.0 };
        let add = plan.add.clone();
        match within(context.git.timeout, "git fast-import", fast_import(import, base.as_deref(), add)).await {
            Ok(lost) => skipped.extend(lost),
            // One name it refuses stops the whole stream. `update-index` passes over such a name.
            Err(err) if mendable(&err) => {
                remove_if_there(&self.git_dir.join(IMPORT_REF))?;
                super::shadow::remove_temporaries(&self.git_dir);
                let rest = Plan { add: plan.add, ..Plan::default() };
                let (written, lost) = self.update(write, rest).await?;
                skipped.extend(lost);
                return Ok((written, skipped));
            }
            Err(err) => return Err(err),
        }
        let spec = format!("{IMPORT_REF}^{{tree}}");
        let written = oid(&context.git.run(self.target(lease), "rev-parse", &["--verify", &spec], None, 1024).await?)?;
        self.write_ref(id, slot, &written)?;
        remove_if_there(&self.git_dir.join(IMPORT_REF))?;
        // `-m` keeps what the index knows of the files it already held, so only new ones are read.
        let read: &[&str] = if plan.kept > 0 { &["-m", &written] } else { &[&written] };
        context.git.run(self.target(lease), "read-tree", read, None, 1024).await?;
        context.git.run(self.target(lease), "update-index", &["-q", "--refresh"], None, 1 << 20).await?;
        Ok((written, skipped))
    }
}
