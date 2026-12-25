//! The files the editor windows have open: the sets of each connection, the watcher of their
//! directories and the lists of Quick open.
//!
//! One supervised task does the looking. With no file open it holds no watcher and no timer and
//! only waits to be woken. With files open it is woken by the watcher, and looks at every file
//! now and then whatever the watcher says, so a watcher that fails or loses notifications costs a
//! late answer, not a wrong one.
//!
//! [`OpenFiles`] is locked on blocking threads only, since looking at a file can take long.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::{ConnectionId, RpcResult};
use fugue_workspace::files::{FileChange, FileIndex, FindResult, OpenFileRef, OpenFiles, OPEN_FILES_MAX};
use fugue_workspace::{Workspace, Workspaces};
use notify::event::{AccessKind, AccessMode};
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::errors::{refused, said};
use super::{lock, Caller, WorkspaceHost, WORKSPACE_FILES};
use crate::events::Event;
use crate::services::gojson;

/// How long notifications are gathered before a look.
const DEBOUNCE: Duration = Duration::from_millis(100);
/// How often every open file is looked at while one is open.
const SAFETY_POLL: Duration = Duration::from_secs(2);
/// How long the lists of Quick open are kept after the last search.
const INDEX_IDLE: Duration = Duration::from_secs(600);
/// Paths gathered before the notifications count as lost.
const PENDING_MAX: usize = 1024;
const WINDOW_ID_MAX_BYTES: usize = 128;

/// What the watcher reported and nobody looked at yet.
#[derive(Default)]
struct Pending {
    paths: HashSet<PathBuf>,
    /// Notifications were lost: every file has to be read again.
    lost: bool,
}

#[derive(Default)]
struct Signal {
    pending: Mutex<Pending>,
    wake: Notify,
}

impl Signal {
    fn record(&self, event: notify::Result<notify::Event>) {
        {
            let mut pending = lock(&self.pending);
            match event {
                Ok(event) if !event.need_rescan() => match event.kind {
                    // Looking at a file opens it: only the end of a write says anything.
                    EventKind::Access(access) if access != AccessKind::Close(AccessMode::Write) => return,
                    _ => pending.paths.extend(event.paths),
                },
                _ => pending.lost = true,
            }
            if pending.paths.len() > PENDING_MAX {
                pending.paths.clear();
                pending.lost = true;
            }
        }
        self.wake.notify_one();
    }
}

pub(super) struct Watch {
    open: Mutex<OpenFiles>,
    index: FileIndex,
    /// When a list was last searched, while lists are held.
    searched: Mutex<Option<Instant>>,
    /// The workspaces as the storage thread last saw them, so that a root that was removed stops
    /// being watched.
    granted: Mutex<HashMap<String, Arc<Workspace>>>,
    /// The connections that closed.
    closed: Mutex<Vec<String>>,
    signal: Arc<Signal>,
}

impl Watch {
    pub(super) fn new() -> Self {
        Self {
            open: Mutex::new(OpenFiles::new()),
            index: FileIndex::new(),
            searched: Mutex::new(None),
            granted: Mutex::new(HashMap::new()),
            closed: Mutex::new(Vec::new()),
            signal: Arc::new(Signal::default()),
        }
    }

    /// Takes in what the storage thread just read or changed. Called on that thread only, so the
    /// last call is the newest state.
    pub(super) fn note(&self, workspace: &Workspace) {
        lock(&self.granted).insert(workspace.id.clone(), Arc::new(workspace.clone()));
    }

    /// Does not block.
    pub(super) fn disconnected(&self, conn: ConnectionId) {
        lock(&self.closed).push(conn.0.to_string());
        self.signal.wake.notify_one();
    }

    /// Drops what closed connections had open and what no root grants any more.
    fn settle(&self, open: &mut OpenFiles) {
        std::mem::take(&mut *lock(&self.closed)).iter().for_each(|owner| open.drop_owner(owner));
        let granted: Vec<Arc<Workspace>> = lock(&self.granted).values().cloned().collect();
        granted.iter().for_each(|workspace| open.retain_roots(workspace));
    }

    /// This host saved `file`. Blocks.
    pub(super) fn saved(&self, file: &OpenFileRef) {
        lock(&self.open).saved(file);
        self.index.clear();
        self.signal.wake.notify_one();
    }

    /// Blocks.
    pub(super) fn find(&self, model: &Workspaces, workspace: &Workspace, query: &str, limit: usize) -> fugue_workspace::Result<FindResult> {
        let found = self.index.find(model, workspace, query, limit);
        *lock(&self.searched) = Some(Instant::now());
        self.signal.wake.notify_one();
        found
    }
}

/// Go's `filepath.Clean` of a path inside a root, the form an event names a file by.
pub(super) fn clean(path: &str) -> String {
    let rooted = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => drop(parts.pop()),
            ".." if rooted => {}
            name => parts.push(name),
        }
    }
    match (rooted, parts.join("/")) {
        (true, joined) => format!("/{joined}"),
        (false, joined) if joined.is_empty() => ".".to_owned(),
        (false, joined) => joined,
    }
}

impl WorkspaceHost {
    /// Replaces the set of files one window of this connection has open.
    pub(super) async fn set_open_files(
        self: Arc<Self>,
        caller: Caller,
        req: pb::SetOpenFilesRequest,
    ) -> RpcResult<pb::SetOpenFilesResponse> {
        if req.window_id.is_empty() {
            return Err(said(Code::InvalidArgument, "window_id is required"));
        }
        if req.window_id.len() > WINDOW_ID_MAX_BYTES {
            return Err(said(Code::InvalidArgument, "window_id is at most 128 bytes"));
        }
        if req.files.len() > OPEN_FILES_MAX {
            return Err(said(Code::InvalidArgument, "too many files are open (at most 256)"));
        }
        let files: Vec<OpenFileRef> = req
            .files
            .into_iter()
            .map(|file| OpenFileRef { workspace_id: file.workspace_id, root_name: file.root_name, path: clean(&file.path) })
            .collect();
        let mut ids: Vec<String> = files.iter().map(|file| file.workspace_id.clone()).collect();
        ids.sort_unstable();
        ids.dedup();
        let workspaces = self
            .on_store(move |host, db| {
                ids.iter()
                    .map(|id| {
                        let workspace = host.model.get(db, id).map_err(refused)?;
                        host.watch.note(&workspace);
                        Ok(workspace)
                    })
                    .collect::<RpcResult<Vec<_>>>()
            })
            .await?;
        let watched = self
            .blocking(move |host| {
                let owner = caller.conn.0.to_string();
                let mut open = lock(&host.watch.open);
                host.watch.settle(&mut open);
                let watched = open.set(&host.model, &workspaces, &owner, &req.window_id, &files).map_err(refused);
                // A root may have gone while the set was read.
                host.watch.settle(&mut open);
                // The connection may have closed while its files were read.
                if host.state.require_leased(caller.conn).is_err() {
                    open.drop_owner(&owner);
                }
                host.watch.signal.wake.notify_one();
                watched
            })
            .await??;
        Ok(pb::SetOpenFilesResponse { watched: i32::try_from(watched).unwrap_or(i32::MAX), ..Default::default() })
    }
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

/// The watcher and the directories it watches, by device and inode.
#[derive(Default)]
struct Looking {
    watcher: Option<RecommendedWatcher>,
    directories: HashMap<PathBuf, (u64, u64)>,
}

/// The identity of a directory that is not a link.
fn identity(path: &Path) -> Option<(u64, u64)> {
    let found = std::fs::symlink_metadata(path).ok().filter(std::fs::Metadata::is_dir)?;
    Some((found.dev(), found.ino()))
}

impl Looking {
    /// Watches exactly `wanted`, and again a directory that was replaced. Returns whether a watch
    /// was added. A directory that cannot be watched is left to the safety poll.
    fn follow(&mut self, wanted: impl IntoIterator<Item = PathBuf>, signal: &Arc<Signal>) -> bool {
        let wanted: HashMap<PathBuf, (u64, u64)> =
            wanted.into_iter().filter_map(|path| identity(&path).map(|found| (path, found))).collect();
        if wanted.is_empty() {
            *self = Self::default();
            return false;
        }
        if self.watcher.is_none() {
            let heard = Arc::clone(signal);
            let config = Config::default().with_follow_symlinks(false);
            self.watcher = RecommendedWatcher::new(move |event| heard.record(event), config).ok();
            self.directories.clear();
        }
        let Some(watcher) = &mut self.watcher else {
            return false;
        };
        self.directories.retain(|path, seen| {
            let keep = wanted.get(path) == Some(seen);
            if !keep {
                // Already gone when the directory is.
                let _gone = watcher.unwatch(path);
            }
            keep
        });
        let mut added = false;
        for (path, found) in wanted {
            if !self.directories.contains_key(&path) && watcher.watch(&path, RecursiveMode::NonRecursive).is_ok() {
                self.directories.insert(path, found);
                added = true;
            }
        }
        added
    }
}

impl WorkspaceHost {
    /// One look: follows the directories, reads what may have changed and publishes it. Returns
    /// whether a file is open. Blocks.
    fn look(&self, looking: &mut Looking, everything: bool) -> bool {
        let watch = &self.watch;
        let mut open = lock(&watch.open);
        watch.settle(&mut open);
        let pending = std::mem::take(&mut *lock(&watch.signal.pending));
        if pending.lost {
            open.mark_all();
            // Start over: a watcher that failed is not heard again.
            *looking = Looking::default();
            watch.index.clear();
        }
        // A file may have changed before its directory was watched.
        let added = looking.follow(open.directories(), &watch.signal);
        for path in &pending.paths {
            open.mark_dirty(path, false);
            if let Some(parent) = path.parent() {
                watch.index.invalidate(parent);
            }
        }
        // Published under the lock, so two looks cannot cross.
        for event in open.poll(!(everything || added || pending.lost)).iter().filter_map(event) {
            // Only fails for an unregistered topic.
            let _unregistered = self.hub.publish(WORKSPACE_FILES, event);
        }
        !open.is_empty()
    }
}

/// Looks until the host stops.
pub(super) async fn run(host: Weak<WorkspaceHost>, stop: CancellationToken) -> Result<(), Error> {
    let Some(signal) = host.upgrade().map(|host| Arc::clone(&host.watch.signal)) else {
        return Ok(());
    };
    let mut looking = Looking::default();
    let mut everything = false;
    let mut poll_at = Instant::now() + SAFETY_POLL;
    loop {
        let Some(strong) = host.upgrade() else {
            return Ok(());
        };
        let (returned, open, forget_at) = tokio::task::spawn_blocking(move || {
            let open = strong.look(&mut looking, everything);
            let mut searched = lock(&strong.watch.searched);
            if searched.is_some_and(|at| at.elapsed() >= INDEX_IDLE) {
                strong.watch.index.clear();
                *searched = None;
            }
            let forget_at = searched.map(|at| at + INDEX_IDLE);
            drop(searched);
            (looking, open, forget_at)
        })
        .await
        .map_err(|err| Error::wrap(Code::Internal, "look at the open files", err))?;
        looking = returned;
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
#[path = "tests/watch.rs"]
mod tests;
