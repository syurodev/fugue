//! The open files of the editor windows. This holds the sets and finds the changes; the host
//! watches [`OpenFiles::directories`], calls [`OpenFiles::mark_dirty`] on a notification and
//! looks on its own timers. A change carries a stamp, never content.
//!
//! Nothing that holds the sets reads the file system for long: [`OpenFiles::plan`] and
//! [`Look::run`] do, on their own, and [`OpenFiles::apply_set`] and [`OpenFiles::apply`] take
//! their results in, leaving out what was made stale meanwhile.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::format::FileStamp;
use super::look::{Found, Fresh, Look, Looked, Place, Plan, Watched};
use crate::fsys::{self, Walk};
use crate::service::{Workspace, Workspaces};
use crate::{Error, Kind, Result};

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

/// Where the file is, once its links are resolved.
fn directory(watched: &Watched) -> Option<PathBuf> {
    watched.resolved.clone().unwrap_or_else(|| watched.place.written()).parent().map(Path::to_path_buf)
}

#[derive(Default)]
pub struct OpenFiles {
    /// Keyed by connection and window.
    sets: BTreeMap<(String, String), Vec<OpenFileRef>>,
    watched: HashMap<OpenFileRef, Watched>,
    serial: u64,
}

fn too_many() -> Error {
    Error::new(Kind::TooManyOpenFiles, "more than 256 files are open")
}

impl OpenFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces one window's set and returns how many of its files are watched: [`OpenFiles::plan`]
    /// and [`OpenFiles::apply_set`] at once.
    pub fn set(
        &mut self,
        service: &Workspaces,
        workspaces: &[Workspace],
        owner: &str,
        window: &str,
        files: &[OpenFileRef],
    ) -> Result<usize> {
        let plan = Self::plan(service, workspaces, files, &self.known())?;
        self.apply_set(owner, window, plan)
    }

    /// The files that are watched already, which [`OpenFiles::plan`] does not read again.
    pub fn known(&self) -> HashSet<OpenFileRef> {
        self.watched.keys().cloned().collect()
    }

    /// Reads the files of one window's set. A file that would leave its root is skipped.
    /// `workspaces` holds every workspace the files name. Reads the file system.
    pub fn plan(service: &Workspaces, workspaces: &[Workspace], files: &[OpenFileRef], known: &HashSet<OpenFileRef>) -> Result<Plan> {
        if files.len() > OPEN_FILES_MAX {
            return Err(too_many());
        }
        let mut plan = Plan { ordered: Vec::new(), fresh: HashMap::new() };
        let unreadable: Arc<[PathBuf]> = service.unreadable_paths().cloned().collect();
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
                // One file the user may not reach does not stop the others from being watched.
                Err(err) if matches!(err.kind, Kind::PathOutsideRoot | Kind::PermissionDenied) => continue,
                Err(err) if err.kind == Kind::FileNotFound => {
                    // Not there yet: it is watched so that its creation shows.
                    if matches!(fsys::walk(root.path.as_ref(), names.clone()), Err(Walk::Outside)) {
                        continue;
                    }
                }
                Err(err) => return Err(err),
            }
            let place = Place { root: PathBuf::from(&root.path), names, unreadable: Arc::clone(&unreadable) };
            let seen = (!known.contains(file)).then(|| {
                let resolved = place.resolve();
                let found = place.found(resolved.as_ref().map(|(place, _)| place), true);
                (found, resolved.map(|(_, path)| path))
            });
            if plan.fresh.insert(file.clone(), Fresh { place, seen }).is_none() {
                plan.ordered.push(file.clone());
            }
        }
        Ok(plan)
    }

    /// Takes a read set in and returns how many of its files are watched.
    pub fn apply_set(&mut self, owner: &str, window: &str, plan: Plan) -> Result<usize> {
        let Plan { mut ordered, fresh } = plan;
        ordered.retain(|file| fresh.contains_key(file) || self.watched.contains_key(file));
        let key = (owner.to_owned(), window.to_owned());
        let count = ordered.len();
        let union: BTreeSet<&OpenFileRef> = self.sets.iter().filter(|(k, _)| **k != key).flat_map(|(_, set)| set).chain(&ordered).collect();
        if union.len() > OPEN_FILES_MAX || (count > 0 && self.sets.len() >= OPEN_SETS_MAX && !self.sets.contains_key(&key)) {
            return Err(too_many());
        }
        match count {
            0 => drop(self.sets.remove(&key)),
            _ => drop(self.sets.insert(key, ordered)),
        }
        for (file, fresh) in fresh {
            self.serial += 1;
            let serial = self.serial;
            self.watched.entry(file).or_insert_with(|| {
                // Not read because it was watched then: the next look reads it.
                let unread = fresh.seen.is_none();
                let (found, resolved) = fresh.seen.unwrap_or((Found { state: None, version: String::new() }, None));
                Watched {
                    place: fresh.place,
                    state: found.state,
                    version: found.version,
                    resolved,
                    force: false,
                    dirty: unread,
                    // It may have changed between the read and the watch.
                    check: true,
                    serial,
                }
            });
        }
        self.prune();
        Ok(count)
    }

    /// How many files the window's set holds.
    pub fn count(&self, owner: &str, window: &str) -> usize {
        self.sets.get(&(owner.to_owned(), window.to_owned())).map_or(0, Vec::len)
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

    fn forget(&mut self, gone: &BTreeSet<OpenFileRef>) {
        for set in self.sets.values_mut() {
            set.retain(|file| !gone.contains(file));
        }
        self.sets.retain(|_, set| !set.is_empty());
        self.prune();
    }

    /// Stops watching what the workspace no longer grants: a removed, moved or invalid root.
    pub fn retain_roots(&mut self, workspace: &Workspace) {
        let granted = |file: &OpenFileRef, watched: &Watched| {
            file.workspace_id != workspace.id
                || workspace.roots.iter().any(|root| {
                    (file.root_name.is_empty() || root.name == file.root_name)
                        && watched.place.root.as_os_str() == root.path.as_str()
                        && !workspace.invalid_roots.contains_key(&root.name)
                })
        };
        let gone = self.watched.iter().filter(|(file, watched)| !granted(file, watched)).map(|(file, _)| file.clone()).collect();
        self.forget(&gone);
    }

    /// Stops watching every file of the workspace `id`.
    pub fn drop_workspace(&mut self, id: &str) {
        let gone = self.watched.keys().filter(|file| file.workspace_id == id).cloned().collect();
        self.forget(&gone);
    }

    pub fn is_empty(&self) -> bool {
        self.watched.is_empty()
    }

    /// The workspaces that have an open file.
    pub fn workspaces(&self) -> BTreeSet<String> {
        self.watched.keys().map(|file| file.workspace_id.clone()).collect()
    }

    /// The directories to watch for the files of the workspace `id`: where each file is once the
    /// links inside its root are resolved.
    pub fn directories(&self, id: &str) -> BTreeSet<PathBuf> {
        self.watched.iter().filter(|(file, _)| file.workspace_id == id).filter_map(|(_, w)| directory(w)).collect()
    }

    /// Marks the files of `directories`, which were not watched until now, to be read again.
    pub fn mark_within(&mut self, directories: &HashSet<PathBuf>) {
        let within = self.watched.values_mut().filter(|w| directory(w).is_some_and(|d| directories.contains(&d)));
        within.for_each(|w| w.dirty = true);
    }

    /// The paths a notification can name an open file by.
    pub fn paths(&self) -> HashSet<PathBuf> {
        self.watched.values().flat_map(|w| std::iter::once(w.place.written()).chain(w.resolved.clone())).collect()
    }

    /// A notification named `path`, or this host just saved it.
    pub fn mark_dirty(&mut self, path: &Path, saved: bool) {
        for watched in self.watched.values_mut() {
            if watched.resolved.as_deref() == Some(path) || watched.place.written() == path {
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

    /// The next look compares size and time of every file.
    pub fn check_all(&mut self) {
        self.watched.values_mut().for_each(|watched| watched.check = true);
    }

    /// What there is to look at in the workspaces `pick` takes. The marks move to the looks.
    pub fn due(&mut self, pick: impl Fn(&str) -> bool) -> Vec<Look> {
        self.watched
            .iter_mut()
            .filter(|(file, w)| (w.force || w.dirty || w.check) && pick(&file.workspace_id))
            .map(|(file, watched)| {
                let look = Look { file: file.clone(), watched: watched.clone() };
                (watched.force, watched.dirty, watched.check) = (false, false, false);
                look
            })
            .collect()
    }

    /// Takes in what was found and returns the files that changed.
    pub fn apply(&mut self, looked: Vec<Looked>) -> Vec<FileChange> {
        let mut changes = Vec::new();
        for looked in looked {
            let Some(watched) = self.watched.get_mut(&looked.file).filter(|w| w.serial == looked.serial) else {
                continue;
            };
            watched.resolved = looked.resolved;
            let Some(Found { state, version }) = looked.found else {
                continue;
            };
            if state == watched.state && version == watched.version && !looked.force {
                continue;
            }
            watched.state = state;
            watched.version.clone_from(&version);
            let stamp = state.map(|(size, mtime_ns)| FileStamp { version, size, mtime_ns }).unwrap_or_default();
            changes.push(FileChange { file: looked.file, deleted: state.is_none(), stamp });
        }
        changes.sort_by(|a, b| a.file.path.cmp(&b.file.path).then_with(|| a.file.cmp(&b.file)));
        changes
    }

    /// The files that changed since the last look: the marked ones, or all of them.
    pub fn poll(&mut self, only_dirty: bool) -> Vec<FileChange> {
        if !only_dirty {
            self.check_all();
        }
        let looked = self.due(|_| true).into_iter().map(Look::run).collect();
        self.apply(looked)
    }
}
