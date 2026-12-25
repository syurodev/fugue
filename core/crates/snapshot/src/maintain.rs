//! Clean-up: refs no snapshot holds are dropped and what they kept is pruned; a shadow repository
//! whose project is gone, that nobody used for the retention, or that is over its disk ceiling is
//! removed. Nothing runs on its own: the host calls it.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::error::{self, Result};
use crate::git::{Lease, Target};
use crate::repo::{remove_if_there, Context, Repo, IMPORT_REF, PROJECT_FILE, REF_PREFIX};
use crate::turns::Turns;

/// What one run cleaned up. The names are shadow directory keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaintenanceReport {
    /// The turn snapshots past the retention.
    pub expired: usize,
    pub removed: Vec<String>,
    pub packed: Vec<String>,
}

fn is_key(name: &str) -> bool {
    name.len() == 24 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The work tree a shadow repository was made for.
fn marker(git_dir: &Path) -> Option<PathBuf> {
    let raw = std::fs::read(git_dir.join(PROJECT_FILE)).ok()?;
    let path = raw.strip_suffix(b"\n").unwrap_or(&raw);
    (!path.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(path)))
}

fn size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .filter_map(std::result::Result::ok)
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

/// The checkpoint directories under the ref prefix.
fn checkpoints(git_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(git_dir.join(REF_PREFIX)) else { return Vec::new() };
    entries.filter_map(std::result::Result::ok).filter_map(|entry| entry.file_name().into_string().ok()).collect()
}

/// When a capture or a release last touched the repository.
fn last_used(git_dir: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(git_dir.join(REF_PREFIX)).or_else(|_| std::fs::metadata(git_dir)).and_then(|meta| meta.modified()).ok()
}

impl Turns {
    /// One clean-up of every shadow repository.
    pub async fn maintain(&self) -> Result<MaintenanceReport> {
        let mut report = MaintenanceReport { expired: self.expire(), ..MaintenanceReport::default() };
        let context = self.store.context().await?;
        let entries = match std::fs::read_dir(self.store.dir()) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(report),
            Err(err) => return Err(error::io("list the shadow repositories", &err)),
        };
        for entry in entries.filter_map(std::result::Result::ok) {
            let Ok(key) = entry.file_name().into_string() else { continue };
            if !is_key(&key) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let git_dir = entry.path();
            let work_tree = marker(&git_dir);
            let repo = self.store.entry(key.clone(), work_tree.clone().unwrap_or_default());
            let lease = repo.lock().await?;
            let live = self.live_ids();
            let held = checkpoints(&git_dir).iter().any(|id| live.contains(id));
            let limits = self.store.limits();
            let idle =
                last_used(&git_dir).and_then(|used| self.clock.now().duration_since(used).ok()).is_some_and(|age| age > limits.retention);
            let gone = work_tree.is_none_or(|tree| !tree.is_dir());
            if !held && (gone || idle || size(&git_dir) > limits.max_project_bytes) {
                repo.forget_tree();
                if std::fs::remove_dir_all(&git_dir).is_ok() {
                    report.removed.push(key);
                }
            } else if sweep(&repo, &context, &lease, &live).await.is_ok() {
                report.packed.push(key);
            }
        }
        report.removed.sort();
        report.packed.sort();
        Ok(report)
    }
}

/// Drops the refs nothing holds, then packs what is left and prunes the rest.
async fn sweep(repo: &Repo, context: &Context, lease: &Lease, live: &HashSet<String>) -> Result<()> {
    for id in checkpoints(&repo.git_dir) {
        if !live.contains(&id) {
            let dir = repo.git_dir.join(REF_PREFIX).join(&id);
            std::fs::remove_dir_all(dir).map_err(|err| error::io("drop a ref", &err))?;
        }
    }
    remove_if_there(&repo.git_dir.join(IMPORT_REF))?;
    repo.forget_tree();
    let target = Target { git_dir: &repo.git_dir, work_tree: None, lease: Some(lease) };
    context.git.run(target, "repack", &["-adq"], None, 1 << 20).await?;
    context.git.run(target, "prune", &["--expire=now"], None, 1 << 20).await?;
    Ok(())
}
