//! Clean-up: refs no snapshot holds are dropped and what they kept is pruned; a shadow repository
//! whose project is gone or that nobody used for the retention is removed. One that stays over its
//! disk ceiling when packed is kept and reported: what it holds is the project, so a new one would
//! be as large. Nothing runs on its own: the host calls it.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use tokio::time::timeout;

use crate::error::{self, Result};
use crate::git::Lease;
use crate::looks::Look;
use crate::repo::{remove_if_there, replace, Context, Repo, IMPORT_REF, PROJECT_FILE, REF_PREFIX};
use crate::turns::Turns;

/// How long a project must be gone, its shadow unused, before the shadow goes: a volume that is
/// not mounted or a directory moved for a moment keeps its history.
const GONE_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Whether there is no directory at `tree`. One that cannot be asked about is not gone.
fn is_gone(tree: &Path) -> bool {
    match std::fs::metadata(tree) {
        Ok(meta) => !meta.is_dir(),
        Err(err) => matches!(err.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory),
    }
}

/// Written after a repository was packed: what did not change since is not packed again.
const PACKED_STAMP: &str = "fugue-packed";

/// What one run cleaned up. The names are shadow directory keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaintenanceReport {
    /// The turn snapshots past the retention.
    pub expired: usize,
    pub removed: Vec<String>,
    pub packed: Vec<String>,
    /// Those that are over [`crate::Limits::max_project_bytes`] when packed.
    pub oversized: Vec<String>,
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

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// When a capture or a release last touched the repository.
fn last_used(git_dir: &Path) -> Option<SystemTime> {
    modified(&git_dir.join(REF_PREFIX)).or_else(|| modified(git_dir))
}

/// What the disk says of one shadow repository.
struct Facts {
    last_used: Option<SystemTime>,
    size: u64,
    /// Something was written since it was last packed.
    changed: bool,
}

fn facts(git_dir: &Path) -> Facts {
    let packed = modified(&git_dir.join(PACKED_STAMP));
    let newer = |name: &str| modified(&git_dir.join(name)) > packed;
    Facts {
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
        let looked = timeout(self.store.limits().turn_cap, self.store.context(&[])).await;
        let context = looked.map_err(|_| error::timed_out("the clean-up"))??;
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
        report.oversized.sort();
        Ok(report)
    }

    pub(crate) async fn maintain_one(&self, context: &Context, key: String, git_dir: &Path, report: &mut MaintenanceReport) -> Result<()> {
        let work_tree = marker(git_dir);
        let repo = self.store.entry(key.clone(), work_tree.clone().unwrap_or_default());
        let lease = repo.lock().await?;
        let live = self.live_ids();
        let found = looked_at(git_dir).await?;
        let checkpoints = repo.checkpoints();
        let held = checkpoints.iter().any(|id| live.contains(id));
        let limits = self.store.limits();
        let unused = found.last_used.and_then(|used| self.clock.now().duration_since(used).ok());
        let idle = unused.is_some_and(|age| age > limits.retention);
        let gone = match work_tree {
            None => true,
            Some(tree) if unused.is_some_and(|age| age > GONE_AFTER) => {
                let named = tree.clone();
                let asked = self.store.looks().run(Look::Name, &tree, move || is_gone(&named));
                matches!(timeout(limits.turn_cap, asked).await, Ok(Ok(true)))
            }
            Some(_) => false,
        };
        // What a turn had no time to check is checked here.
        let damaged = !held && repo.unchecked.load(Ordering::Acquire) && repo.found_damaged(context, &lease).await;
        if !held && (gone || idle) || damaged {
            repo.discard_off(&lease).await?;
            report.removed.push(key);
            return Ok(());
        }
        let mut size = found.size;
        if found.changed || checkpoints.iter().any(|id| !live.contains(id)) || repo.prune_is_due(&live) {
            sweep(&repo, context, &lease, &live).await?;
            report.packed.push(key.clone());
            size = looked_at(git_dir).await?.size;
        }
        if size > limits.max_project_bytes {
            report.oversized.push(key);
        }
        Ok(())
    }
}

/// Drops the refs nothing holds, then packs what is left and prunes the rest.
async fn sweep(repo: &Repo, context: &Context, lease: &Lease, live: &HashSet<String>) -> Result<()> {
    for id in repo.checkpoints() {
        if !live.contains(&id) {
            let dir = repo.git_dir.join(REF_PREFIX).join(&id);
            std::fs::remove_dir_all(dir).map_err(|err| error::io("drop a ref", &err))?;
        }
    }
    remove_if_there(&repo.git_dir.join(IMPORT_REF))?;
    repo.forget_tree();
    if repo.collect_garbage(context, lease).await? {
        repo.pruned(live)?;
    }
    replace(&repo.git_dir.join(PACKED_STAMP), b"")
}
