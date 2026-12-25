//! The files the editor windows have open: the sets of each connection and the lists of Quick
//! open. The sets are locked for memory work only: what reads a file runs outside the lock, in a
//! lane of `work` here and in `look`, so a file system that hangs holds up nothing else.
//!
//! Callers: the modules of this service.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::{ConnectionId, RpcResult};
use fugue_workspace::files::{FileIndex, FindResult, OpenFileRef, OpenFiles, OPEN_FILES_MAX};
use fugue_workspace::{Workspace, Workspaces};
use tokio::time::Instant;

use super::errors::{refused, said};
use super::notice::Signal;
use super::work::Lane;
use super::{lock, Caller, WorkspaceHost};

const WINDOW_ID_MAX_BYTES: usize = 128;

pub(super) struct Watch {
    /// Never held while a file is read.
    pub(super) open: Mutex<OpenFiles>,
    pub(super) index: FileIndex,
    /// When a list was last searched, while lists are held.
    pub(super) searched: Mutex<Option<Instant>>,
    /// The workspaces as they were last read, so that a root that was removed stops being
    /// watched. A deleted one is not here.
    granted: Mutex<HashMap<String, Arc<Workspace>>>,
    /// The connections that closed, and the files this host saved, both waiting to be taken in.
    closed: Mutex<Vec<String>>,
    saved: Mutex<Vec<OpenFileRef>>,
    pub(super) signal: Arc<Signal>,
}

impl Watch {
    pub(super) fn new() -> Self {
        Self {
            open: Mutex::new(OpenFiles::new()),
            index: FileIndex::new(),
            searched: Mutex::new(None),
            granted: Mutex::new(HashMap::new()),
            closed: Mutex::new(Vec::new()),
            saved: Mutex::new(Vec::new()),
            signal: Arc::new(Signal::default()),
        }
    }

    /// Takes in what was just read or changed. Called in the change lane of the workspace only,
    /// so the last call is the newest state.
    pub(super) fn note(&self, workspace: &Workspace) {
        lock(&self.granted).insert(workspace.id.clone(), Arc::new(workspace.clone()));
    }

    /// The workspace `id` was deleted.
    pub(super) fn forget(&self, id: &str) {
        lock(&self.granted).remove(id);
        self.signal.wake.notify_one();
    }

    /// The workspace `id` as it was last read.
    pub(super) fn seen(&self, id: &str) -> Option<Arc<Workspace>> {
        lock(&self.granted).get(id).cloned()
    }

    /// Does not block.
    pub(super) fn disconnected(&self, conn: ConnectionId) {
        lock(&self.closed).push(conn.0.to_string());
        self.signal.wake.notify_one();
    }

    /// Drops what closed connections had open and what no root grants any more, and takes in the
    /// saves.
    pub(super) fn settle(&self, open: &mut OpenFiles) {
        std::mem::take(&mut *lock(&self.closed)).iter().for_each(|owner| open.drop_owner(owner));
        for id in open.workspaces() {
            match self.seen(&id) {
                Some(workspace) => open.retain_roots(&workspace),
                None => open.drop_workspace(&id),
            }
        }
        std::mem::take(&mut *lock(&self.saved)).iter().for_each(|file| open.saved(file));
    }

    /// This host saved `file`. Does not wait for any look.
    pub(super) fn saved(&self, file: OpenFileRef) {
        lock(&self.saved).push(file);
        self.index.clear();
        self.signal.wake.notify_one();
    }

    /// Blocks.
    pub(super) fn find(
        &self,
        model: &Workspaces,
        workspace: &Workspace,
        query: &str,
        limit: usize,
        stop: &AtomicBool,
    ) -> fugue_workspace::Result<FindResult> {
        let found = self.index.find_until(model, workspace, query, limit, stop);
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
    /// Replaces the set of files one window of this connection has open. The files of a workspace
    /// that does not answer are not watched.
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
        let mut files: Vec<OpenFileRef> = req
            .files
            .into_iter()
            .map(|file| OpenFileRef { workspace_id: file.workspace_id, root_name: file.root_name, path: clean(&file.path) })
            .collect();
        let mut ids: Vec<String> = files.iter().map(|file| file.workspace_id.clone()).collect();
        ids.sort_unstable();
        ids.dedup();
        let loads = futures::future::join_all(ids.iter().map(|id| self.try_load(id.clone()))).await;
        let mut workspaces = Vec::with_capacity(ids.len());
        let mut silent = HashSet::new();
        for (id, load) in ids.iter().zip(loads) {
            match load? {
                Some(workspace) => workspaces.push(workspace.map_err(refused)?),
                None => drop(silent.insert(id.clone())),
            }
        }
        files.retain(|file| !silent.contains(&file.workspace_id));
        let lane = workspaces.first().map(|workspace| workspace.id.clone()).unwrap_or_default();
        let host = Arc::clone(&self);
        // Read and taken in by one thread, so a caller that goes away leaves no half of it.
        let watched = self
            .work
            .run(&lane, Lane::Files, self.wait, move || {
                let known = lock(&host.watch.open).known();
                workspaces.iter().for_each(|workspace| (host.probe)(&workspace.id));
                let plan = OpenFiles::plan(&host.model, &workspaces, &files, &known)?;
                let owner = caller.conn.0.to_string();
                let mut open = lock(&host.watch.open);
                host.watch.settle(&mut open);
                let watched = open.apply_set(&owner, &req.window_id, plan);
                // A root may have gone while the set was read.
                host.watch.settle(&mut open);
                // The connection may have closed while its files were read.
                if host.state.require_leased(caller.conn).is_err() {
                    open.drop_owner(&owner);
                }
                host.watch.signal.wake.notify_one();
                watched
            })
            .await?
            .map_err(refused)?;
        Ok(pb::SetOpenFilesResponse { watched: i32::try_from(watched).unwrap_or(i32::MAX), ..Default::default() })
    }
}

#[cfg(test)]
#[path = "tests/watch.rs"]
pub(super) mod tests;
