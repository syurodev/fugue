//! Writing what the plan found into the index, then the tree and its ref.

use std::collections::HashSet;
use std::sync::{Arc, PoisonError};

use super::capture::{Cancel, Context};
use super::import::{store, Import};
use super::plan::Plan;
use super::{Repo, Slot};
use crate::error::{self, Result};
use crate::git::{within, Lease};
use crate::limits::{Skip, SkipReason};
use crate::safefs::Tree;

/// The bound of a listing: far above what the file ceiling allows.
pub(super) const MAX_LISTING: usize = 256 << 20;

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

/// What one write needs.
pub(super) struct Write<'a> {
    pub(super) context: &'a Context,
    pub(super) lease: &'a Lease,
    pub(super) tree: &'a Arc<Tree>,
    pub(super) id: &'a str,
    pub(super) slot: Slot,
}

impl Repo {
    async fn index(&self, context: &Context, lease: &Lease, args: &[&str], input: &[u8]) -> Result<()> {
        if input.is_empty() {
            return Ok(());
        }
        self.forget_tree();
        context.git.run(self.target(lease), "update-index", args, Some(input), 1 << 20).await.map(drop)
    }

    async fn remove(&self, context: &Context, lease: &Lease, paths: &[Vec<u8>]) -> Result<()> {
        let input = nul_joined(paths.iter().map(Vec::as_slice));
        self.index(context, lease, &["-z", "--force-remove", "--stdin"], &input).await
    }

    async fn write_tree(&self, context: &Context, lease: &Lease) -> Result<String> {
        oid(&context.git.run(self.target(lease), "write-tree", &[], None, 1024).await?)
    }

    /// Applies the plan and returns the tree, with what could not be written after all.
    pub(super) async fn write(&self, write: Write<'_>, plan: Plan, cancel: &Cancel) -> Result<(String, Vec<Skip>)> {
        let Write { context, lease, tree, id, slot } = write;
        self.remove(context, lease, &plan.remove).await?;
        let new = !plan.add.is_empty();
        let mut read = plan.add;
        read.extend(plan.refresh);
        let mut skipped = Vec::new();
        if !read.is_empty() {
            let import = Import { repo: self, context, lease, tree, cancel: &cancel.0 };
            let stored = within(context.git.timeout, "git fast-import", store(import, read)).await;
            if stored.is_err() {
                // The report of a fast-import that stopped names what it was given.
                super::shadow::remove_temporaries(&self.git_dir);
            }
            let stored = stored?;
            self.remove(context, lease, &stored.gone).await?;
            skipped = stored.skipped;
            if !stored.info.is_empty() {
                self.index(context, lease, &["-z", "--index-info"], &stored.info).await?;
                // The entries came without a note of the files: git compares each once and notes it.
                context.git.run(self.target(lease), "update-index", &["-q", "--refresh"], None, 1 << 20).await?;
                if new {
                    skipped.extend(self.left_out(context, lease, &stored.info).await?);
                }
            }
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
    async fn left_out(&self, context: &Context, lease: &Lease, asked: &[u8]) -> Result<Vec<Skip>> {
        let held = context.git.run(self.target(lease), "ls-files", &["-z", "--cached"], None, MAX_LISTING).await?;
        let held: HashSet<&[u8]> = held.split(|b| *b == 0).collect();
        let asked = asked.split(|b| *b == 0).filter_map(|line| line.splitn(2, |b| *b == b'\t').nth(1));
        let lost = asked.filter(|path| !held.contains(path));
        Ok(lost.map(|path| Skip { path: path.to_vec(), reason: SkipReason::Refused, bytes: 0 }).collect())
    }
}
