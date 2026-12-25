//! Clean-up: refs no snapshot holds are dropped and what they kept is pruned; a shadow repository
//! whose project is gone, that nobody used for the retention, or that stays over its disk ceiling
//! when packed is removed. Nothing runs on its own: the host calls it.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::error::{self, Result};
use crate::git::Lease;
use crate::repo::{remove_if_there, replace, Context, Repo, IMPORT_REF, PROJECT_FILE, REF_PREFIX};
use crate::turns::Turns;

/// Written after a repository was packed: what did not change since is not packed again.
const PACKED_STAMP: &str = "fugue-packed";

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

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// When a capture or a release last touched the repository.
fn last_used(git_dir: &Path) -> Option<SystemTime> {
    modified(&git_dir.join(REF_PREFIX)).or_else(|| modified(git_dir))
}

/// What the disk says of one shadow repository.
struct Facts {
    checkpoints: Vec<String>,
    last_used: Option<SystemTime>,
    size: u64,
    /// Something was written since it was last packed.
    changed: bool,
}

fn facts(git_dir: &Path) -> Facts {
    let packed = modified(&git_dir.join(PACKED_STAMP));
    let newer = |name: &str| modified(&git_dir.join(name)) > packed;
    Facts {
        checkpoints: checkpoints(git_dir),
        last_used: last_used(git_dir),
        size: size(git_dir),
        changed: packed.is_none() || newer("index") || newer(REF_PREFIX) || git_dir.join(IMPORT_REF).exists(),
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|_| error::internal("the clean-up stopped"))
}

async fn looked_at(git_dir: &Path) -> Result<Facts> {
    let dir = git_dir.to_path_buf();
    blocking(move || facts(&dir)).await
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
            // One that cannot be worked on now, such as one an earlier host still cleans, waits.
            let _ = self.maintain_one(&context, key, &entry.path(), &mut report).await;
        }
        report.removed.sort();
        report.packed.sort();
        Ok(report)
    }

    pub(crate) async fn maintain_one(&self, context: &Context, key: String, git_dir: &Path, report: &mut MaintenanceReport) -> Result<()> {
        let work_tree = marker(git_dir);
        let repo = self.store.entry(key.clone(), work_tree.clone().unwrap_or_default());
        let lease = repo.lock().await?;
        let live = self.live_ids();
        let found = looked_at(git_dir).await?;
        let held = found.checkpoints.iter().any(|id| live.contains(id));
        let limits = self.store.limits();
        let idle = found.last_used.and_then(|used| self.clock.now().duration_since(used).ok()).is_some_and(|age| age > limits.retention);
        let gone = work_tree.is_none_or(|tree| !tree.is_dir());
        let mut remove = !held && (gone || idle);
        if !remove {
            let over = found.size > limits.max_project_bytes;
            let stale = found.changed || over || found.checkpoints.iter().any(|id| !live.contains(id));
            if stale {
                sweep(&repo, context, &lease, &live).await?;
                // Packing may be all it needed; starting over costs a whole cold snapshot.
                remove = !held && over && looked_at(git_dir).await?.size > limits.max_project_bytes;
                if !remove {
                    report.packed.push(key.clone());
                }
            }
        }
        if remove {
            let gone = Arc::clone(&repo);
            blocking(move || gone.discard()).await??;
            report.removed.push(key);
        }
        Ok(())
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
    repo.collect_garbage(context, lease).await?;
    replace(&repo.git_dir.join(PACKED_STAMP), b"")
}
