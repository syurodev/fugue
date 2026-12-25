//! The task that looks at the open files. With no file open it holds no watcher and no timer and
//! only waits to be woken. With files open it is woken by the watcher, and looks at every file
//! now and then whatever the watcher says, so a watcher that fails or loses notifications costs a
//! late answer, not a wrong one.
//!
//! The files of one workspace are looked at by one thread at a time, away from the task and from
//! the sets, so a root that hangs silences its own workspace only. The task takes in what the
//! threads found and publishes it: only one publishes, so two looks of a file cannot cross.
//!
//! Callers: the service, which starts it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_workspace::files::{FileChange, Look, Looked, OpenFiles};
use serde::Serialize;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::notice::{identity, Watches};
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

/// What one thread found in one workspace.
struct Seen {
    id: String,
    looked: Vec<Looked>,
    directories: Directories,
}

#[derive(Default)]
pub(super) struct Looker {
    watches: Watches,
    /// The directories of each workspace as its last look found them.
    directories: HashMap<String, Directories>,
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
    /// One step: takes in what was reported and found, follows the directories and starts the
    /// looks that are due. It reads no file, and watches a directory, a system call on a path,
    /// with the sets unlocked. Returns whether a file is open.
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
            // Start over: a watcher that failed is not heard again.
            self.watches = Watches::default();
            watch.index.clear();
        }
        pending.changed.iter().for_each(|directory| watch.index.invalidate(directory));
        let wanted = {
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
                self.directories.insert(seen.id, seen.directories);
            }
            if everything {
                open.check_all();
            }
            self.wanted(host, &open, &pending.replaced)
        };
        let added = self.watches.follow(&wanted, &pending.replaced, &watch.signal);
        let mut open = lock(&watch.open);
        // A file may have changed before its directory was watched, and kept its size and time.
        open.mark_within(&added);
        self.start(host, &mut open, everything);
        !open.is_empty()
    }

    /// Listens for the open files and returns their directories to watch, as the looks found them.
    fn wanted(&mut self, host: &WorkspaceHost, open: &OpenFiles, dead: &HashSet<PathBuf>) -> HashMap<PathBuf, (u64, u64)> {
        let workspaces = open.workspaces();
        self.directories.retain(|id, _| workspaces.contains(id));
        let mut wanted = HashMap::new();
        for (id, known) in &mut self.directories {
            let now = open.directories(id);
            // A watch of a removed directory is dead, whatever took its place.
            known.retain(|directory, _| now.contains(directory) && !dead.contains(directory));
            wanted.extend(known.iter().filter_map(|(directory, found)| Some((directory.clone(), (*found)?))));
        }
        let listened = workspaces.iter().flat_map(|id| open.directories(id)).collect();
        host.watch.signal.listen_for(open.paths(), listened);
        wanted
    }

    /// Starts a thread for each workspace that has something to look at and none looking.
    fn start(&mut self, host: &Arc<WorkspaceHost>, open: &mut OpenFiles, everything: bool) {
        for id in open.workspaces() {
            let directories = open.directories(&id);
            let known = self.directories.get(&id);
            let unknown = directories.iter().any(|directory| !known.is_some_and(|known| known.contains_key(directory)));
            let Some(held) = host.work.try_hold(&id, Lane::Look) else {
                continue;
            };
            let looks = open.due(|workspace| workspace == id);
            if !looks.is_empty() || unknown || everything {
                self.look(host, held, id, looks, directories);
            }
        }
    }

    fn look(&mut self, host: &WorkspaceHost, held: Held, id: String, looks: Vec<Look>, directories: BTreeSet<PathBuf>) {
        self.looking += 1;
        let (seen, probe, signal) = (Arc::clone(&self.seen), Arc::clone(&host.probe), Arc::clone(&host.watch.signal));
        tokio::task::spawn_blocking(move || {
            probe(&id);
            let looked = looks.into_iter().map(Look::run).collect();
            let directories = directories.into_iter().map(|directory| (directory.clone(), identity(&directory))).collect();
            lock(&seen).push(Seen { id, looked, directories });
            drop(held);
            signal.wake.notify_one();
        });
    }

    #[cfg(test)]
    pub(super) fn looking(&self) -> usize {
        self.looking
    }

    #[cfg(test)]
    pub(super) fn watched(&self) -> HashSet<PathBuf> {
        self.watches.watched()
    }

    /// The looks that ended and wait to be taken in.
    #[cfg(test)]
    pub(super) fn found(&self) -> usize {
        lock(&self.seen).len()
    }

    #[cfg(test)]
    pub(super) fn deafen(&mut self) {
        self.watches.deafen();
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
        // Watching a directory is a system call on a path.
        let (returned, open, forget_at) = tokio::task::spawn_blocking(move || {
            let open = looker.step(&strong, everything);
            let mut searched = lock(&strong.watch.searched);
            if searched.is_some_and(|at| at.elapsed() >= INDEX_IDLE) {
                strong.watch.index.clear();
                *searched = None;
            }
            let forget_at = searched.map(|at| at + INDEX_IDLE);
            drop(searched);
            (looker, open, forget_at)
        })
        .await
        .map_err(|err| Error::wrap(Code::Internal, "look at the open files", err))?;
        looker = returned;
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
