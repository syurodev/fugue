//! The open files of the editor windows. This holds the sets and finds the changes; the host
//! watches [`OpenFiles::directories`], calls [`OpenFiles::mark_dirty`] on a notification and
//! [`OpenFiles::poll`] on its own timers. A change carries a stamp, never content.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use super::format::FileStamp;
use super::read::FILE_READ_MAX_BYTES;
use crate::fsys::{self, Identity, Walk};
use crate::service::{Workspace, Workspaces};
use crate::{config, Error, Kind, Result};

/// The most files watched for all windows together.
pub const OPEN_FILES_MAX: usize = 256;
/// The most windows, of all connections, that have a set.
const OPEN_SETS_MAX: usize = 64;

/// One open file.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpenFileRef {
    pub workspace_id: String,
    pub root_name: String,
    pub path: String,
}

pub struct FileChange {
    pub file: OpenFileRef,
    pub deleted: bool,
    pub stamp: FileStamp,
}

impl std::fmt::Debug for OpenFileRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenFileRef").field("workspace_id", &self.workspace_id).finish_non_exhaustive()
    }
}

impl std::fmt::Debug for FileChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileChange").field("file", &self.file).field("deleted", &self.deleted).finish_non_exhaustive()
    }
}

struct Watched {
    root: PathBuf,
    names: Vec<std::ffi::OsString>,
    /// The data directory, which no look goes through.
    data: Vec<Identity>,
    /// Size and time; `None` when there is no such file.
    state: Option<(u64, i64)>,
    /// The hash of the content last seen, empty for what is not hashed.
    version: String,
    force: bool,
    dirty: bool,
}

impl Watched {
    /// What the path leads to now, never outside the root.
    fn look(&self, hash: bool) -> Option<((u64, i64), String)> {
        let place = fsys::walk(&self.root, self.names.clone()).ok()?;
        if !place.identified() || place.passes_through(&self.data) {
            return None;
        }
        let (mut file, stat) = place.open_regular().ok()?;
        let stamp = FileStamp::of(&stat);
        let mut version = String::new();
        if hash && stamp.size <= FILE_READ_MAX_BYTES as u64 {
            if let Ok(raw) = fsys::read_up_to(&mut file, FILE_READ_MAX_BYTES + 1) {
                if raw.len() <= FILE_READ_MAX_BYTES {
                    version = config::hash(&raw);
                }
            }
        }
        Some(((stamp.size, stamp.mtime_ns), version))
    }
}

#[derive(Default)]
pub struct OpenFiles {
    /// Keyed by connection and window.
    sets: BTreeMap<(String, String), Vec<OpenFileRef>>,
    watched: HashMap<OpenFileRef, Watched>,
}

impl OpenFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces one window's set and returns how many of its files are watched. A file that would
    /// leave its root is skipped. `workspaces` holds every workspace the files name.
    pub fn set(
        &mut self,
        service: &Workspaces,
        workspaces: &[Workspace],
        owner: &str,
        window: &str,
        files: &[OpenFileRef],
    ) -> Result<usize> {
        let too_many = || Error::new(Kind::TooManyOpenFiles, "more than 256 files are open");
        if files.len() > OPEN_FILES_MAX {
            return Err(too_many());
        }
        let key = (owner.to_owned(), window.to_owned());
        let mut ordered = Vec::new();
        let mut fresh = HashMap::new();
        for file in files {
            let Some(workspace) = workspaces.iter().find(|w| w.id == file.workspace_id) else {
                return Err(Error::new(Kind::NotFound, "workspace not found"));
            };
            let root = service.usable_root(workspace, &file.root_name)?;
            let Some(names) = fsys::clean_relative(&file.path).filter(|names| !names.is_empty()) else {
                continue;
            };
            match service.target(workspace, &file.root_name, &file.path) {
                Ok(_) => {}
                Err(err) if err.kind == Kind::PathOutsideRoot => continue,
                Err(err) if err.kind == Kind::FileNotFound => {
                    // Not there yet: it is watched so that its creation shows.
                    if matches!(fsys::walk(root.path.as_ref(), names.clone()), Err(Walk::Outside)) {
                        continue;
                    }
                }
                Err(err) => return Err(err),
            }
            let mut watched = Watched {
                root: PathBuf::from(&root.path),
                names,
                data: service.data_dirs(),
                state: None,
                version: String::new(),
                force: false,
                dirty: false,
            };
            // Read only for a file that was not watched yet.
            if !self.watched.contains_key(file) {
                (watched.state, watched.version) = watched.look(true).map_or_else(Default::default, |(state, v)| (Some(state), v));
            }
            if fresh.insert(file.clone(), watched).is_none() {
                ordered.push(file.clone());
            }
        }
        let union: BTreeSet<&OpenFileRef> = self.sets.iter().filter(|(k, _)| **k != key).flat_map(|(_, set)| set).chain(&ordered).collect();
        if union.len() > OPEN_FILES_MAX || (self.sets.len() >= OPEN_SETS_MAX && !self.sets.contains_key(&key)) {
            return Err(too_many());
        }
        let count = ordered.len();
        match count {
            0 => drop(self.sets.remove(&key)),
            _ => drop(self.sets.insert(key, ordered)),
        }
        for (file, watched) in fresh {
            self.watched.entry(file).or_insert(watched);
        }
        self.prune();
        Ok(count)
    }

    fn prune(&mut self) {
        let union: BTreeSet<&OpenFileRef> = self.sets.values().flatten().collect();
        self.watched.retain(|file, _| union.contains(file));
    }

    /// Forgets every set of a connection.
    pub fn drop_owner(&mut self, owner: &str) {
        self.sets.retain(|(o, _), _| o != owner);
        self.prune();
    }

    /// Stops watching what the workspace no longer grants: a removed, moved or invalid root.
    pub fn retain_roots(&mut self, workspace: &Workspace) {
        let granted = |file: &OpenFileRef, watched: &Watched| {
            file.workspace_id != workspace.id
                || workspace.roots.iter().any(|root| {
                    (file.root_name.is_empty() || root.name == file.root_name)
                        && watched.root.as_os_str() == root.path.as_str()
                        && !workspace.invalid_roots.contains_key(&root.name)
                })
        };
        let gone: BTreeSet<OpenFileRef> =
            self.watched.iter().filter(|(file, watched)| !granted(file, watched)).map(|(file, _)| file.clone()).collect();
        for set in self.sets.values_mut() {
            set.retain(|file| !gone.contains(file));
        }
        self.sets.retain(|_, set| !set.is_empty());
        self.prune();
    }

    pub fn is_empty(&self) -> bool {
        self.watched.is_empty()
    }

    /// The directories to watch.
    pub fn directories(&self) -> BTreeSet<PathBuf> {
        self.watched
            .values()
            .map(|w| {
                let mut path = w.root.clone();
                path.extend(&w.names[..w.names.len().saturating_sub(1)]);
                path
            })
            .collect()
    }

    /// A notification named `path`, or this host just saved it.
    pub fn mark_dirty(&mut self, path: &std::path::Path, saved: bool) {
        for watched in self.watched.values_mut() {
            let mut full = watched.root.clone();
            full.extend(&watched.names);
            if full == path {
                watched.dirty = true;
                watched.force |= saved;
            }
        }
    }

    /// This host saved `file`: the next look reports it even if it looks unchanged.
    pub fn saved(&mut self, file: &OpenFileRef) {
        if let Some(watched) = self.watched.get_mut(file) {
            watched.dirty = true;
            watched.force = true;
        }
    }

    /// Notifications were lost: the next look reads every file.
    pub fn mark_all(&mut self) {
        self.watched.values_mut().for_each(|watched| watched.dirty = true);
    }

    /// The files that changed since the last look: the marked ones, or all of them.
    pub fn poll(&mut self, only_dirty: bool) -> Vec<FileChange> {
        let mut changes = Vec::new();
        for (file, watched) in &mut self.watched {
            if only_dirty && !watched.dirty && !watched.force {
                continue;
            }
            let force = std::mem::take(&mut watched.force);
            // A notification is checked by content: a write can keep the size and the time.
            let notified = std::mem::take(&mut watched.dirty);
            if !force && !notified && watched.look(false).map(|(state, _)| state) == watched.state {
                continue;
            }
            // One look gives all of a change.
            let (state, version) = watched.look(true).map_or_else(Default::default, |(state, v)| (Some(state), v));
            if state == watched.state && version == watched.version && !force {
                continue;
            }
            watched.state = state;
            watched.version.clone_from(&version);
            let stamp = state.map(|(size, mtime_ns)| FileStamp { version, size, mtime_ns }).unwrap_or_default();
            changes.push(FileChange { file: file.clone(), deleted: state.is_none(), stamp });
        }
        changes.sort_by(|a, b| a.file.path.cmp(&b.file.path).then_with(|| a.file.cmp(&b.file)));
        changes
    }
}
