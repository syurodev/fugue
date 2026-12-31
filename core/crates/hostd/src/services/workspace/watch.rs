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
use fugue_workspace::files::{FileIndex, FindResult, NamedFile, NamedHits, OpenFileRef, OpenFiles, Plan, OPEN_FILES_MAX};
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
    pub(super) signal: Arc<Signal>,
}

impl Watch {
    pub(super) fn new() -> Self {
        Self {
            open: Mutex::new(OpenFiles::new()),
            index: FileIndex::new(),
            searched: Mutex::new(None),
            granted: Mutex::new(HashMap::new()),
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

    /// Drops what the connection had open. Does not wait for any file.
    pub(super) fn disconnected(&self, conn: ConnectionId) {
        lock(&self.open).drop_owner(&conn.0.to_string());
        self.signal.wake.notify_one();
    }

    /// Drops what no root grants any more.
    pub(super) fn settle(&self, open: &mut OpenFiles) {
        for id in open.workspaces() {
            match self.seen(&id) {
                Some(workspace) => open.retain_roots(&workspace),
                None => open.drop_workspace(&id),
            }
        }
    }

    /// This host saved `file`. Does not wait for any look.
    pub(super) fn saved(&self, file: OpenFileRef) {
        lock(&self.open).saved(&file);
        self.index.clear();
        self.signal.wake.notify_one();
    }

    /// Blocks. As [`Workspaces::named_elsewhere`], with the lists of [`Watch::find`].
    pub(super) fn named_elsewhere(
        &self,
        model: &Workspaces,
        workspace: &Workspace,
        named: &NamedFile<'_>,
        touched: &[String],
        expired: &dyn Fn() -> bool,
        stop: &AtomicBool,
    ) -> NamedHits {
        let found = model.named_elsewhere(workspace, &self.index, named, touched, expired, stop);
        *lock(&self.searched) = Some(Instant::now());
        self.signal.wake.notify_one();
        found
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
pub(crate) fn clean(path: &str) -> String {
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
    /// Replaces the set of files one window of this connection has open. Of a workspace that does
    /// not answer, the files that are watched already stay so, and the others are left out.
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
        let mut unread: Vec<OpenFileRef>;
        (unread, files) = files.into_iter().partition(|file| silent.contains(&file.workspace_id));
        // Each workspace's files are read in its own lane: one that does not answer takes no place
        // of another, and only its files stay unread.
        let known = Arc::new(lock(&self.watch.open).known());
        let reads = workspaces.into_iter().map(|workspace| {
            let named: Vec<OpenFileRef> = files.iter().filter(|file| file.workspace_id == workspace.id).cloned().collect();
            let (host, known, work) = (Arc::clone(&self), Arc::clone(&known), &self.work);
            let wait = self.wait;
            async move {
                let id = workspace.id.clone();
                let read = move || {
                    (host.probe)(&workspace.id);
                    OpenFiles::plan(&host.model, std::slice::from_ref(&workspace), &named, &known)
                };
                let read = work.try_run(&id, Lane::Files, wait, read).await;
                (id, read)
            }
        });
        let mut plan = Plan::default();
        for (id, read) in futures::future::join_all(reads).await {
            match read? {
                Some(read) => plan.add(read.map_err(refused)?),
                None => unread.extend(files.iter().filter(|file| file.workspace_id == id).cloned()),
            }
        }
        unread.into_iter().for_each(|file| plan.keep(file));
        // All is read before anything is taken in: a caller that goes away leaves no half of it.
        let owner = caller.conn.0.to_string();
        let mut open = lock(&self.watch.open);
        self.watch.settle(&mut open);
        let applied = open.apply_set(&owner, &req.window_id, plan);
        // A root may have gone while the set was read.
        self.watch.settle(&mut open);
        // The connection may have closed while its files were read.
        if self.state.require_leased(caller.conn).is_err() {
            open.drop_owner(&owner);
        }
        let watched = applied.map(|_| open.count(&owner, &req.window_id)).map_err(refused)?;
        drop(open);
        self.watch.signal.wake.notify_one();
        Ok(pb::SetOpenFilesResponse { watched: i32::try_from(watched).unwrap_or(i32::MAX), ..Default::default() })
    }
}

#[cfg(test)]
#[path = "tests/watch.rs"]
pub(super) mod tests;
