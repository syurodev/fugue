//! What a rule came to cover must leave the shadow repository, also when a snapshot taken before
//! still holds it: a mark in the repository says so until a prune has run. And whether the
//! repository itself is damaged.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::time::timeout;

use super::capture::Context;
use super::{remove_if_there, replace, Repo, IMPORT_REF, REF_PREFIX};
use crate::error::Result;
use crate::git::{Lease, Target};

/// The checkpoints a due prune waits for, one a line.
const PRUNE_FILE: &str = "fugue-prune-due";

impl Repo {
    /// The checkpoint directories under the ref prefix.
    pub(crate) fn checkpoints(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.git_dir.join(REF_PREFIX)) else { return Vec::new() };
        entries.filter_map(std::result::Result::ok).filter_map(|entry| entry.file_name().into_string().ok()).collect()
    }

    /// Marks that objects are to go once no checkpoint that has a ref now is held: only one of
    /// those can reach them.
    pub(crate) fn mark_prune_due(&self) -> Result<()> {
        replace(&self.git_dir.join(PRUNE_FILE), self.checkpoints().join("\n").as_bytes())
    }

    fn waits_for(&self) -> Option<Vec<String>> {
        let raw = std::fs::read_to_string(self.git_dir.join(PRUNE_FILE)).ok()?;
        Some(raw.lines().filter(|line| !line.is_empty()).map(str::to_owned).collect())
    }

    /// Whether a prune is due and no checkpoint of `live` holds it back.
    pub(crate) fn prune_is_due(&self, live: &HashSet<String>) -> bool {
        self.waits_for().is_some_and(|ids| !ids.iter().any(|id| live.contains(id)))
    }

    /// Takes the mark away, after a prune that nothing in `live` held back.
    pub(crate) fn pruned(&self, live: &HashSet<String>) -> Result<()> {
        if self.prune_is_due(live) {
            remove_if_there(&self.git_dir.join(PRUNE_FILE))?;
        }
        Ok(())
    }

    /// Runs a prune that is due. A ref that a host that is gone left behind goes first.
    pub(crate) async fn prune_due(&self, context: &Context, lease: &Lease, live: &HashSet<String>) -> Result<()> {
        let Some(ids) = self.waits_for().filter(|ids| !ids.iter().any(|id| live.contains(id))) else { return Ok(()) };
        for id in ids {
            // A line that is no id names no ref.
            let _ = self.drop_checkpoint(&id);
        }
        remove_if_there(&self.git_dir.join(IMPORT_REF))?;
        self.unsettled();
        if self.collect_garbage(context, lease).await? {
            self.settled();
            self.pruned(live)?;
        }
        Ok(())
    }

    /// [`Repo::damaged`] as far as there is time for it. In a turn it has a part of the cap, and a
    /// check that did not end is left by the turns to priming and the clean-up, which have the time.
    pub(crate) async fn found_damaged(&self, context: &Context, lease: &Lease) -> bool {
        if self.unchecked.swap(true, Ordering::AcqRel) && context.check_within.is_some() {
            return false;
        }
        let limit = context.check_within.unwrap_or(Duration::MAX);
        let Ok(Ok(found)) = timeout(limit, self.damaged(context, lease)).await else { return false };
        self.unchecked.store(false, Ordering::Release);
        found
    }

    /// Whether the shadow repository is damaged, asked of it alone: nothing of the work tree is
    /// read. Every object is read, so this runs only after a failure.
    pub(crate) async fn damaged(&self, context: &Context, lease: &Lease) -> Result<bool> {
        if !self.git_dir.join("HEAD").is_file() || !self.git_dir.join("objects").is_dir() {
            return Ok(true);
        }
        let bare = Target { git_dir: &self.git_dir, work_tree: None, lease: Some(lease) };
        let reaches = ["--connectivity-only", "--no-dangling", "--no-progress"];
        if context.git.finds_fault(bare, "fsck", &reaches).await? {
            return Ok(true);
        }
        context.git.finds_fault(bare, "cat-file", &["--batch-all-objects", "--batch"]).await
    }
}
