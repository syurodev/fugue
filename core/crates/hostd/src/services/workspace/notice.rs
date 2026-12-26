//! What the file system tells about the open files, and the one place that uses the `notify`
//! crate. Only what concerns an open file is kept, so what is kept is bounded by the open files
//! and a storm of changes elsewhere costs a lookup each.
//!
//! Each workspace has a watcher of its own: a watcher adds its watches on one thread, so one that
//! hangs on a directory hears nothing more.
//!
//! Callers: `watch` and `look`.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};

use super::lock;

/// What is listened for.
#[derive(Default)]
struct Interest {
    /// The paths a notification can name an open file by.
    files: HashSet<PathBuf>,
    /// Their directories.
    directories: HashSet<PathBuf>,
}

/// What the watcher reported and nobody looked at yet.
#[derive(Default)]
pub(super) struct Pending {
    /// Open files that were named.
    pub(super) files: HashSet<PathBuf>,
    /// Directories of open files in which something happened.
    pub(super) changed: HashSet<PathBuf>,
    /// Directories that were removed or renamed, whose watches are dead.
    pub(super) replaced: HashSet<PathBuf>,
    /// Notifications were lost: every file has to be read again.
    pub(super) lost: bool,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.files.is_empty() && self.changed.is_empty() && self.replaced.is_empty() && !self.lost
    }
}

#[derive(Default)]
pub(super) struct Signal {
    interest: Mutex<Interest>,
    pending: Mutex<Pending>,
    pub(super) wake: Notify,
}

impl Signal {
    pub(super) fn listen_for(&self, files: HashSet<PathBuf>, directories: HashSet<PathBuf>) {
        *lock(&self.interest) = Interest { files, directories };
    }

    pub(super) fn take(&self) -> Pending {
        std::mem::take(&mut *lock(&self.pending))
    }

    /// Puts a loss back without waking: it is made up later.
    pub(super) fn lose(&self) {
        lock(&self.pending).lost = true;
    }

    fn record(&self, event: notify::Result<notify::Event>) {
        {
            let interest = lock(&self.interest);
            let mut pending = lock(&self.pending);
            match event {
                Ok(event) if !event.need_rescan() => {
                    let dead = matches!(event.kind, EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)));
                    // Looking at a file opens it: only the end of a write says anything.
                    if matches!(event.kind, EventKind::Access(access) if access != AccessKind::Close(AccessMode::Write)) {
                        return;
                    }
                    for path in event.paths {
                        if let Some(parent) = path.parent().filter(|parent| interest.directories.contains(*parent)) {
                            pending.changed.insert(parent.to_path_buf());
                        }
                        if dead && interest.directories.contains(&path) {
                            pending.replaced.insert(path.clone());
                        }
                        if interest.files.contains(&path) {
                            pending.files.insert(path);
                        }
                    }
                }
                _ => pending.lost = true,
            }
            if pending.is_empty() {
                return;
            }
        }
        self.wake.notify_one();
    }
}

/// The identity of a directory that is not a link. Reads the file system.
pub(super) fn identity(path: &Path) -> Option<(u64, u64)> {
    let found = std::fs::symlink_metadata(path).ok().filter(std::fs::Metadata::is_dir)?;
    Some((found.dev(), found.ino()))
}

/// The most watchers at once, each an inotify instance and a thread: a user has few instances,
/// and other programs need theirs. The workspaces beyond are only polled.
const MAX_WATCHERS: usize = 16;

/// The watchers there may still be.
#[derive(Clone)]
pub(super) struct Places(Arc<Semaphore>);

impl Places {
    fn of(count: usize) -> Self {
        Self(Arc::new(Semaphore::new(count)))
    }
}

impl Default for Places {
    fn default() -> Self {
        Self::of(MAX_WATCHERS)
    }
}

/// The watcher of one workspace and the directories it watches, by device and inode. Watching is
/// a system call on a path: only the thread that looks at the workspace calls [`Watches::follow`].
#[derive(Default)]
pub(super) struct Watches {
    watcher: Option<(RecommendedWatcher, OwnedSemaphorePermit)>,
    directories: HashMap<PathBuf, (u64, u64)>,
}

impl Watches {
    /// Watches exactly `wanted`, and again a directory that was replaced: one with another
    /// identity, or one of `dead`, since a new directory can get the identity of the removed one.
    /// Returns the directories a watch was added to. One that cannot be watched is left to the
    /// safety poll. `before` is called ahead of each watch that is added.
    pub(super) fn follow(
        &mut self,
        wanted: &HashMap<PathBuf, (u64, u64)>,
        dead: &HashSet<PathBuf>,
        signal: &Arc<Signal>,
        places: &Places,
        before: &dyn Fn(),
    ) -> HashSet<PathBuf> {
        if wanted.is_empty() {
            *self = Self::default();
            return HashSet::new();
        }
        if self.watcher.is_none() {
            let heard = Arc::clone(signal);
            let config = Config::default().with_follow_symlinks(false);
            let place = Arc::clone(&places.0).try_acquire_owned().ok();
            self.watcher = place.and_then(|place| Some((RecommendedWatcher::new(move |event| heard.record(event), config).ok()?, place)));
            self.directories.clear();
        }
        let Some((watcher, _)) = &mut self.watcher else {
            return HashSet::new();
        };
        self.directories.retain(|path, seen| {
            let keep = wanted.get(path) == Some(seen) && !dead.contains(path);
            if !keep {
                // Already gone when the directory is.
                let _gone = watcher.unwatch(path);
            }
            keep
        });
        let mut added = HashSet::new();
        for (path, found) in wanted {
            if self.directories.contains_key(path) {
                continue;
            }
            before();
            if watcher.watch(path, RecursiveMode::NonRecursive).is_ok() {
                self.directories.insert(path.clone(), *found);
                added.insert(path.clone());
            }
        }
        added
    }

    #[cfg(test)]
    pub(super) fn watched(&self) -> HashSet<PathBuf> {
        self.directories.keys().cloned().collect()
    }

    #[cfg(test)]
    pub(super) fn has_watcher(&self) -> bool {
        self.watcher.is_some()
    }

    /// Stops hearing while every directory still counts as watched, as a watcher that failed.
    #[cfg(test)]
    pub(super) fn deafen(&mut self) {
        if let Some((watcher, _)) = &mut self.watcher {
            self.directories.keys().for_each(|path| assert!(watcher.unwatch(path).is_ok()));
        }
    }
}

#[cfg(test)]
#[path = "tests/notice.rs"]
mod tests;
