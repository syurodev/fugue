//! The task that looks at the open files. With no file open it holds no watcher and no timer and
//! only waits to be woken. With files open it is woken by the watchers, and looks at every file
//! now and then whatever they say, so a watcher that fails or loses notifications costs a late
//! answer. Not so for a write that keeps size and time: its notification, or a reported loss,
//! alone shows that one.
//!
//! The files of one workspace are looked at by one thread at a time, away from the task and from
//! the sets. That thread also watches their directories, with a watcher of the workspace's own,
//! so a root that hangs, in a read or in a watch, silences its own workspace only. The task
//! itself touches no file: it takes in what the threads found and publishes it, and only one
//! publishes, so two looks of a file cannot cross.
//!
//! Callers: the service, which starts it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use fugue_platform::errcode::Error;
use fugue_workspace::files::{FileChange, Look, Looked, OpenFiles};
use serde::Serialize;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::notice::{identity, Places, Watches};
use super::work::{Held, Lane};
use super::{lock, WorkspaceHost, WORKSPACE_FILES};
use crate::events::Event;
use crate::services::gojson;

/// How long notifications are gathered before a look.
const DEBOUNCE: Duration = Duration::from_millis(100);
/// How often every open file is looked at while one is open.
const SAFETY_POLL: Duration = Duration::from_secs(2);
/// How long the lists of Quick open are kept after the last search.
const INDEX_IDLE: Duration = Duration::from_secs(600);
/// The least time between two readings of every file because notifications were lost.
const RESCAN_APART: Duration = Duration::from_secs(1);

/// What a directory was: its device and inode, `None` when it is not there.
type Directories = HashMap<PathBuf, Option<(u64, u64)>>;

/// What one thread is to do in one workspace.
struct Due {
    id: String,
    looks: Vec<Look>,
    directories: BTreeSet<PathBuf>,
    dead: HashSet<PathBuf>,
    watches: Arc<Mutex<Watches>>,
}

/// What one thread found in one workspace.
struct Seen {
    id: String,
    looked: Vec<Looked>,
    directories: Directories,
    /// The directories that were not watched until this look.
    added: HashSet<PathBuf>,
}

/// What is kept of one workspace with open files.
#[derive(Default)]
struct Space {
    /// Locked by the thread that looks at the workspace, and by nothing else.
    watches: Arc<Mutex<Watches>>,
    /// The directories as the last look found them.
    directories: Directories,
    /// The directories the last thread was given to watch.
    followed: BTreeSet<PathBuf>,
    /// Directories whose watches are dead, for the next thread.
    dead: HashSet<PathBuf>,
}

#[derive(Default)]
pub(super) struct Looker {
    spaces: HashMap<String, Space>,
    places: Places,
    /// Threads that look now.
    looking: usize,
    seen: Arc<Mutex<Vec<Seen>>>,
    rescanned: Option<Instant>,
}

#[derive(Serialize)]
struct Changed<'a> {
    workspace_id: &'a str,
    root_name: &'a str,
    path: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    version: &'a str,
    #[serde(skip_serializing_if = "is_zero")]
    size: u64,
    #[serde(skip_serializing_if = "is_zero")]
    mtime_ns: i64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    deleted: bool,
}

fn is_zero<T: Default + PartialEq>(n: &T) -> bool {
    *n == T::default()
}

/// The event is never latest-for-key: a dropped change would hide an edit, so a slow reader is
/// ended with `resync_required` instead.
fn event(change: &FileChange) -> Option<Event> {
    let payload = gojson::marshal(&Changed {
        workspace_id: &change.file.workspace_id,
        root_name: &change.file.root_name,
        path: &change.file.path,
        version: &change.stamp.version,
        size: change.stamp.size,
        mtime_ns: change.stamp.mtime_ns,
        deleted: change.deleted,
    });
    payload.ok().map(|payload| Event::new("file_changed", payload))
}

impl Looker {
    /// One step: takes in what was reported and found and starts the looks that are due. It
    /// touches no file. Returns whether a file is open.
    pub(super) fn step(&mut self, host: &Arc<WorkspaceHost>, everything: bool) -> bool {
        let watch = &host.watch;
        let finished = std::mem::take(&mut *lock(&self.seen));
        let mut pending = watch.signal.take();
        if pending.lost && self.rescanned.is_some_and(|at| at.elapsed() < RESCAN_APART) {
            pending.lost = false;
            watch.signal.lose();
        }
        if pending.lost {
            self.rescanned = Some(Instant::now());
            // Start over: a watcher that failed is not heard again. One that a thread holds now
            // goes when that thread ends.
            for space in self.spaces.values_mut() {
                space.watches = Arc::default();
                space.followed.clear();
            }
            watch.index.clear();
        }
        pending.changed.iter().for_each(|directory| watch.index.invalidate(directory));
        let mut open = lock(&watch.open);
        watch.settle(&mut open);
        if pending.lost {
            open.mark_all();
        }
        pending.files.iter().for_each(|path| open.mark_dirty(path, false));
        for seen in finished {
            self.looking -= 1;
            for event in open.apply(seen.looked).iter().filter_map(event) {
                // Only fails for an unregistered topic.
                let _unregistered = host.hub.publish(WORKSPACE_FILES, event);
            }
            // A file may have changed before its directory was watched, and kept its size and
            // time.
            open.mark_within(&seen.added);
            if let Some(space) = self.spaces.get_mut(&seen.id) {
                space.directories = seen.directories;
            }
        }
        if everything {
            open.check_all();
        }
        let workspaces = open.workspaces();
        self.spaces.retain(|id, _| workspaces.contains(id));
        let listened = workspaces.iter().flat_map(|id| open.directories(id)).collect();
        watch.signal.listen_for(open.paths(), listened);
        self.start(host, &mut open, &pending.replaced, everything);
        !open.is_empty()
    }

    /// Starts a thread for each workspace that has something to look at or to watch, and none
    /// looking.
    fn start(&mut self, host: &Arc<WorkspaceHost>, open: &mut OpenFiles, dead: &HashSet<PathBuf>, everything: bool) {
        for id in open.workspaces() {
            let directories = open.directories(&id);
            let space = self.spaces.entry(id.clone()).or_default();
            // The watcher may still hold one that no file is in just now.
            space.dead.extend(dead.iter().filter(|d| directories.contains(*d) || space.followed.contains(*d)).cloned());
            let Some(held) = host.work.try_hold(&id, Lane::Look) else {
                continue;
            };
            let looks = open.due(|workspace| workspace == id);
            let unknown = directories.iter().any(|directory| !space.directories.contains_key(directory));
            // A file that was closed leaves a watch to remove.
            if looks.is_empty() && !unknown && !everything && space.followed == directories && space.dead.is_empty() {
                continue;
            }
            space.followed.clone_from(&directories);
            let dead = std::mem::take(&mut space.dead);
            let watches = Arc::clone(&space.watches);
            self.look(host, held, Due { id, looks, directories, dead, watches });
        }
    }

    fn look(&mut self, host: &WorkspaceHost, held: Held, due: Due) {
        self.looking += 1;
        let (seen, probe, signal) = (Arc::clone(&self.seen), Arc::clone(&host.probe), Arc::clone(&host.watch.signal));
        let (places, model) = (self.places.clone(), Arc::clone(&host.model));
        tokio::task::spawn_blocking(move || {
            let Due { id, looks, directories, dead, watches } = due;
            probe(&id);
            let directories: Directories = directories.into_iter().map(|directory| (directory.clone(), identity(&directory))).collect();
            let found = directories.iter().filter_map(|(directory, found)| Some((directory.clone(), (*found)?)));
            // A file that is not there names the directory it would be in, wherever that leads.
            let wanted = found.filter(|(directory, _)| model.may_watch(directory)).collect();
            // Watched before the files are read, so that a later change is heard.
            let added = lock(&watches).follow(&wanted, &dead, &signal, &places, &|| probe(&id));
            // Its last holder drops the watcher, which is this thread if the task let go of it.
            drop(watches);
            let looked = looks.into_iter().map(Look::run).collect();
            lock(&seen).push(Seen { id, looked, directories, added });
            drop(held);
            signal.wake.notify_one();
        });
    }

    #[cfg(test)]
    pub(super) fn looking(&self) -> usize {
        self.looking
    }

    /// What is watched, of the workspaces no thread looks at now.
    #[cfg(test)]
    pub(super) fn watched(&self) -> HashSet<PathBuf> {
        self.spaces.values().filter_map(|space| space.watches.try_lock().ok()).flat_map(|watches| watches.watched()).collect()
    }

    #[cfg(test)]
    pub(super) fn watchers(&self) -> usize {
        self.spaces.values().filter(|space| space.watches.try_lock().is_ok_and(|watches| watches.has_watcher())).count()
    }

    #[cfg(test)]
    pub(super) fn deafen(&mut self) {
        self.spaces.values().for_each(|space| lock(&space.watches).deafen());
    }
}

/// Looks until the host stops.
pub(super) async fn run(host: Weak<WorkspaceHost>, stop: CancellationToken) -> Result<(), Error> {
    let Some(signal) = host.upgrade().map(|host| Arc::clone(&host.watch.signal)) else {
        return Ok(());
    };
    let mut looker = Looker::default();
    let mut everything = false;
    let mut poll_at = Instant::now() + SAFETY_POLL;
    loop {
        let Some(strong) = host.upgrade() else {
            return Ok(());
        };
        let open = looker.step(&strong, everything);
        let forget_at = {
            let mut searched = lock(&strong.watch.searched);
            if searched.is_some_and(|at| at.elapsed() >= INDEX_IDLE) {
                strong.watch.index.clear();
                *searched = None;
            }
            searched.map(|at| at + INDEX_IDLE)
        };
        drop(strong);
        if everything || !open {
            poll_at = Instant::now() + SAFETY_POLL;
        }
        let timer = match (open, forget_at) {
            (true, forget_at) => Some(forget_at.map_or(poll_at, |at| at.min(poll_at))),
            (false, forget_at) => forget_at,
        };
        let timer = async move {
            match timer {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = signal.wake.notified() => {
                tokio::select! {
                    () = stop.cancelled() => return Ok(()),
                    () = tokio::time::sleep(DEBOUNCE) => {}
                }
                everything = open && Instant::now() >= poll_at;
            }
            () = timer => everything = Instant::now() >= poll_at,
        }
    }
}

#[cfg(test)]
#[path = "tests/look.rs"]
mod tests;
