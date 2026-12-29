//! One directory's shadow repository: where it is, how it is set up, who may work on it and the
//! refs that keep its snapshot trees. The layout is the Go host's, so either host reads it.

mod capture;
mod enclosing;
mod import;
mod outer;
mod plan;
mod prune;
mod shadow;
mod stamp;
mod write;

use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::sync::watch;

#[cfg(test)]
pub(crate) use capture::note_unopened;
pub use capture::Captured;
pub(crate) use capture::{Cancel, Context};
pub(crate) use enclosing::linked_worktree;
#[cfg(test)]
pub(crate) use enclosing::owned_by;
#[cfg(test)]
pub(crate) use plan::{listing, refused, Scanner};
pub(crate) use stamp::Stamp;

use crate::error::{self, Result};
use crate::git::{Git, Lease, Target};

/// Which tree of a checkpoint a ref keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Before,
    After,
}

impl Slot {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
        }
    }
}

pub(crate) const REF_PREFIX: &str = "refs/fugue/cp";
pub(crate) const IMPORT_REF: &str = "refs/fugue/import-tmp";
pub(crate) const PROJECT_FILE: &str = "fugue-project";
/// No conversion on the way in, and no attribute of the tree may hide a file's lines from the diff.
const ATTRIBUTES: &str = "* -text -ident -filter !diff -merge -crlf -working-tree-encoding\n";
/// What a killed git leaves behind and would block every later run.
const STALE_LOCKS: [&str; 4] = ["index.lock", "packed-refs.lock", "config.lock", "refs/fugue/import-tmp.lock"];

/// The directory key and the canonical path of a work tree.
pub fn project_key(work_tree: &Path) -> Result<(String, PathBuf)> {
    if !work_tree.is_absolute() {
        return Err(error::invalid("the project path is not absolute"));
    }
    let real = std::fs::canonicalize(work_tree).map_err(|err| error::io("resolve the project path", &err))?;
    if !real.is_dir() {
        return Err(error::invalid("the project path is not a directory"));
    }
    let sum = Sha256::digest(real.as_os_str().as_bytes());
    Ok((sum.iter().take(12).map(|byte| format!("{byte:02x}")).collect(), real))
}

/// The priming of a directory has its repository.
pub(crate) struct Priming<'a>(&'a watch::Sender<bool>);

impl Drop for Priming<'_> {
    fn drop(&mut self) {
        self.0.send_replace(false);
    }
}

pub(crate) struct Repo {
    pub(crate) work_tree: PathBuf,
    pub(crate) git_dir: PathBuf,
    gate: Arc<tokio::sync::Mutex<()>>,
    /// True while the priming of the directory has the repository.
    priming: Arc<watch::Sender<bool>>,
    ready: AtomicBool,
    /// The tree of the index as it is now, when it was written since the last change.
    pub(crate) last_tree: Mutex<Option<String>>,
    /// The turn snapshots that have a ref here.
    pub(crate) holds: AtomicUsize,
    /// How often a rule came to cover a recorded file.
    pub(crate) drops: AtomicU64,
    /// A git command on this repository failed in a way damage would explain.
    pub(crate) suspect: AtomicBool,
    /// A check for damage began and did not end.
    pub(crate) unchecked: AtomicBool,
    /// A command may have been killed and left temporary files.
    dirty: AtomicBool,
    pub(crate) index_cache: outer::IndexCache,
}

impl Repo {
    pub(crate) fn new(work_tree: PathBuf, git_dir: PathBuf) -> Self {
        Self {
            work_tree,
            git_dir,
            gate: Arc::default(),
            priming: Arc::new(watch::Sender::new(false)),
            ready: AtomicBool::new(false),
            last_tree: Mutex::new(None),
            holds: AtomicUsize::new(0),
            drops: AtomicU64::new(0),
            suspect: AtomicBool::new(false),
            unchecked: AtomicBool::new(false),
            dirty: AtomicBool::new(true),
            index_cache: Mutex::default(),
        }
    }

    /// The same shadow repository, with the same turn-taking, for a work tree.
    pub(crate) fn of(&self, work_tree: PathBuf) -> Self {
        Self { gate: Arc::clone(&self.gate), priming: Arc::clone(&self.priming), ..Self::new(work_tree, self.git_dir.clone()) }
    }

    /// Says that the priming has the repository, until the guard goes.
    pub(crate) fn priming(&self) -> Priming<'_> {
        self.priming.send_replace(true);
        Priming(&self.priming)
    }

    /// Ends once one priming has had the repository for `limit`, counted from now or from when it
    /// got it. One that ends sooner is not waited out.
    pub(crate) async fn primed_for(&self, limit: Duration) {
        let mut priming = self.priming.subscribe();
        loop {
            // The sender lives as long as `self`.
            let _ = priming.wait_for(|priming| *priming).await;
            if tokio::time::timeout(limit, priming.wait_for(|priming| !*priming)).await.is_err() {
                return;
            }
        }
    }

    /// Waits for the repository and clears what a killed git left: one git at a time works on it,
    /// and the host owns the data directory alone.
    pub(crate) async fn lock(&self) -> Result<Lease> {
        let lease: Lease = Arc::new(Arc::clone(&self.gate).lock_owned().await);
        // Free at once unless a clean-up of a host that is gone still removes objects.
        drop(self.removal_lock()?);
        for name in STALE_LOCKS {
            remove_if_there(&self.git_dir.join(name))?;
        }
        if self.dirty.swap(false, Ordering::AcqRel) {
            shadow::remove_temporaries(&self.git_dir);
        }
        Ok(lease)
    }

    /// Says that what runs now may leave temporary files, until [`Repo::settled`].
    pub(crate) fn unsettled(&self) {
        self.dirty.store(true, Ordering::Release);
    }

    pub(crate) fn settled(&self) {
        self.dirty.store(false, Ordering::Release);
    }

    /// The lock a clean-up holds while it removes objects; `None` before the repository exists.
    pub(crate) fn removal_lock(&self) -> Result<Option<shadow::RemovalLock>> {
        shadow::RemovalLock::take(&self.git_dir)
    }

    /// Removes the shadow repository, to be made anew. Nothing outside its directory is touched:
    /// no link in it is followed.
    pub(crate) fn discard(&self) -> Result<()> {
        self.ready.store(false, Ordering::Release);
        self.suspect.store(false, Ordering::Release);
        self.unchecked.store(false, Ordering::Release);
        self.forget_tree();
        *self.index_cache.lock().unwrap_or_else(PoisonError::into_inner) = None;
        match std::fs::remove_dir_all(&self.git_dir) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(error::io("remove the shadow repository", &err)),
            _ => Ok(()),
        }
    }

    /// [`Repo::discard`] off the async threads: a shadow repository may be large. The lease goes
    /// with it, so nothing works on the repository before the removal ended, also when the caller
    /// is gone.
    pub(crate) async fn discard_off(self: &Arc<Self>, lease: &Lease) -> Result<()> {
        let (repo, lease) = (Arc::clone(self), Arc::clone(lease));
        let removal = tokio::task::spawn_blocking(move || {
            let _lease = lease;
            repo.discard()
        });
        removal.await.map_err(|_| error::internal("removing the shadow repository stopped"))?
    }

    #[cfg(test)]
    pub(crate) fn gate(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.gate)
    }

    pub(crate) fn forget_tree(&self) {
        *self.last_tree.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub(crate) fn target<'a>(&'a self, lease: &'a Lease) -> Target<'a> {
        Target { git_dir: &self.git_dir, work_tree: Some(&self.work_tree), lease: Some(lease) }
    }

    /// Creates and configures the repository. A setup that did not finish is done again.
    pub(crate) async fn ensure(&self, git: &Git, lease: &Lease) -> Result<()> {
        if self.ready.load(Ordering::Acquire) && self.git_dir.join("HEAD").is_file() {
            return Ok(());
        }
        self.forget_tree();
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(&self.git_dir).map_err(|err| error::io("create the shadow directory", &err))?;
        if !self.git_dir.join("HEAD").is_file() {
            let bare = Target { git_dir: &self.git_dir, work_tree: None, lease: Some(lease) };
            let dir = self.git_dir.as_os_str();
            let shared = "--shared=0600".as_ref();
            let args = ["--bare".as_ref(), "--quiet".as_ref(), "--template=".as_ref(), shared, dir];
            git.output(bare, "init", &args, None, 1024).await?;
        }
        self.configure()?;
        self.ready.store(true, Ordering::Release);
        Ok(())
    }

    /// The configuration of the shadow repository, written whole: nothing added to it survives.
    /// What `git init` found out about the file system (letter case) is kept.
    fn configure(&self) -> Result<()> {
        let old = std::fs::read(self.git_dir.join("config")).unwrap_or_default();
        let ignore_case = String::from_utf8_lossy(&old).lines().any(|line| line.trim() == "ignorecase = true");
        let mut config = String::from(
            "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n\tautocrlf = false\n\tsafecrlf = false\n\
             \tquotepath = false\n\tsymlinks = true\n\tfsmonitor = false\n\thooksPath = /dev/null\n\tlooseCompression = 0\n\tfsync = none\n\
             \tsharedRepository = 0600\n",
        );
        if ignore_case {
            config.push_str("\tignorecase = true\n");
        }
        if cfg!(target_os = "macos") {
            config.push_str("\tprecomposeunicode = true\n");
        }
        config.push_str("[index]\n\tthreads = true\n\tversion = 4\n[gc]\n\tauto = 0\n[advice]\n\tignoredHook = false\n");
        std::fs::set_permissions(&self.git_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|err| error::io("protect the shadow directory", &err))?;
        replace(&self.git_dir.join("config"), config.as_bytes())?;
        private_dirs(&self.git_dir.join("info")).map_err(|err| error::io("create the info directory", &err))?;
        replace(&self.git_dir.join("info/attributes"), ATTRIBUTES.as_bytes())?;
        let mut marker = self.work_tree.as_os_str().as_bytes().to_vec();
        marker.push(b'\n');
        replace(&self.git_dir.join(PROJECT_FILE), &marker)
    }

    /// Keeps `tree` under the checkpoint, as a loose ref.
    pub(crate) fn write_ref(&self, id: &str, slot: Slot, tree: &str) -> Result<()> {
        let dir = self.git_dir.join(REF_PREFIX).join(checkpoint(id)?);
        private_dirs(&dir).map_err(|err| error::io("create the ref directory", &err))?;
        replace(&dir.join(slot.as_str()), format!("{tree}\n").as_bytes())
    }

    /// Forgets a checkpoint: its trees may then be pruned.
    pub(crate) fn drop_checkpoint(&self, id: &str) -> Result<()> {
        let dir = self.git_dir.join(REF_PREFIX).join(checkpoint(id)?);
        for slot in [Slot::Before, Slot::After] {
            remove_if_there(&dir.join(slot.as_str()))?;
        }
        // Left in place when something else is in it.
        let _ = std::fs::remove_dir(dir);
        Ok(())
    }
}

/// A checkpoint id that can name a ref and nothing outside it.
fn checkpoint(id: &str) -> Result<&str> {
    let plain = !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    plain.then_some(id).ok_or_else(|| error::invalid("the checkpoint id is not a plain name"))
}

pub(crate) fn remove_if_there(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(error::io("remove a shadow file", &err)),
        _ => Ok(()),
    }
}

fn private_dirs(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// Writes `data` beside `path`, readable by the owner only, and renames it over.
pub(crate) fn replace(path: &Path, data: &[u8]) -> Result<()> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true).mode(0o600);
    let written = options.open(&beside).and_then(|mut file| file.write_all(data));
    written.and_then(|()| std::fs::rename(&beside, path)).map_err(|err| error::io("write a shadow file", &err))
}
