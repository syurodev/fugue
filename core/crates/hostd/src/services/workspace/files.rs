//! Reading, listing, saving and finding the files of the roots, and the image and baseline calls.
//! The model confines every path to a root at use; here a call only gets its workspace and runs in
//! a lane of it on a blocking thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::{RpcError, RpcResult};
use fugue_workspace::files::{LocalContent, OpenAction, OpenFileRef};
use fugue_workspace::{Kind, Workspace};

use super::errors::{refused, said};
use super::work::{Begun, Lane};
use super::{links, marks, watch, Caller, WorkspaceHost};
use crate::errors::rpc_error;
use crate::services::dedup::fingerprint;

const QUERY_MAX_BYTES: usize = 256;

/// A count as the API carries it. Files are capped far below the limit.
pub(super) fn wire(n: impl TryInto<i64>) -> i64 {
    n.try_into().unwrap_or(i64::MAX)
}

/// Tells the thread of a call that its caller is gone.
struct Abandoned(Arc<AtomicBool>);

impl Drop for Abandoned {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn bounds(start_line: i64, end_line: i64) -> RpcResult<()> {
    match start_line < 0 || end_line < 0 {
        true => Err(said(Code::InvalidArgument, "line bounds must not be negative")),
        false => Ok(()),
    }
}

impl WorkspaceHost {
    /// The workspace as it is now.
    pub(super) async fn current(self: &Arc<Self>, id: String) -> RpcResult<Workspace> {
        self.on_workspace(id, |host, db, id| {
            let workspace = host.model.get(db, id).map_err(refused)?;
            host.watch.note(&workspace);
            Ok(workspace)
        })
        .await?
    }

    /// Runs `work` on the workspace `id` in `lane`.
    pub(super) async fn with_workspace<T: Send + 'static>(
        self: &Arc<Self>,
        id: String,
        lane: Lane,
        work: impl FnOnce(&Self, &Workspace) -> fugue_workspace::Result<T> + Send + 'static,
    ) -> RpcResult<T> {
        let workspace = self.current(id.clone()).await?;
        let host = Arc::clone(self);
        let done = self.work.run(&id, lane, self.wait, move || {
            (host.probe)(&workspace.id);
            work(&host, &workspace)
        });
        done.await?.map_err(refused)
    }

    pub(super) async fn read_file(
        self: Arc<Self>,
        _: Caller,
        req: pb::ReadWorkspaceFileRequest,
    ) -> RpcResult<pb::ReadWorkspaceFileResponse> {
        bounds(req.start_line, req.end_line)?;
        let read = self
            .with_workspace(req.workspace_id, Lane::Files, move |host, ws| {
                host.model.read_file(ws, &req.root_name, &req.path, req.start_line, req.end_line)
            })
            .await?;
        Ok(pb::ReadWorkspaceFileResponse {
            content: read.content,
            total_lines: wire(read.total_lines),
            language: read.language.to_owned(),
            truncated: read.truncated,
            version: read.stamp.version,
            line_ending: read.format.line_ending.as_str().to_owned(),
            bom: read.format.bom,
            final_newline: read.format.final_newline,
            read_only: read.read_only.is_some(),
            read_only_reason: read.read_only.map(|why| why.as_str().to_owned()).unwrap_or_default(),
            size: wire(read.stamp.size),
            mtime_ns: read.stamp.mtime_ns,
            ..Default::default()
        })
    }

    pub(super) async fn list_dir(self: Arc<Self>, _: Caller, req: pb::ListWorkspaceDirRequest) -> RpcResult<pb::ListWorkspaceDirResponse> {
        let entries =
            self.with_workspace(req.workspace_id, Lane::Files, move |host, ws| host.model.list_dir(ws, &req.root_name, &req.path)).await?;
        let entries = entries
            .into_iter()
            .map(|entry| pb::DirEntry {
                name: entry.name,
                kind: if entry.is_dir { "dir" } else { "file" }.to_owned(),
                size: wire(entry.size),
                ignored: entry.ignored,
                ..Default::default()
            })
            .collect();
        Ok(pb::ListWorkspaceDirResponse { entries, ..Default::default() })
    }

    pub(super) async fn read_image(self: Arc<Self>, _: Caller, req: pb::ReadLocalImageRequest) -> RpcResult<pb::ReadLocalImageResponse> {
        let image = self
            .with_workspace(req.workspace_id, Lane::Files, move |host, ws| host.model.read_local_image(ws, &req.root_name, &req.path))
            .await?;
        // Both sides are capped far below `i32`.
        let side = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
        Ok(pb::ReadLocalImageResponse {
            media_type: image.info.media_type.to_owned(),
            width: side(image.info.width),
            height: side(image.info.height),
            data: image.data,
            ..Default::default()
        })
    }

    pub(super) async fn read_local_file(self: Arc<Self>, _: Caller, req: pb::ReadLocalFileRequest) -> RpcResult<pb::ReadLocalFileResponse> {
        bounds(req.start_line, req.end_line)?;
        if !req.link.is_empty() {
            let link = self
                .with_workspace(req.workspace_id, Lane::Files, move |host, ws| {
                    links::follow(&host.model, ws, &req.root_name, &req.path, &req.link)
                })
                .await?;
            return Ok(pb::ReadLocalFileResponse { kind: "link".to_owned(), link: Some(link).into(), ..Default::default() });
        }
        let basis = match req.marks {
            true => Some(self.marks_basis(&req.workspace_id, &req.root_name, &req.path, &req.marks_session_id).await?),
            false => None,
        };
        let file = self
            .with_workspace(req.workspace_id, Lane::Files, move |host, ws| {
                let known = match &basis {
                    Some(basis) => basis.known(&req.known_stamp, req.marks_full_old_line),
                    None => Some(req.known_stamp.as_str()).filter(|known| !known.is_empty()),
                };
                let mut file = match host.model.read_local_file_since(ws, &req.root_name, &req.path, (req.start_line, req.end_line), known)
                {
                    // An answer, not an error: a client is told apart from a path it may not name.
                    Err(err) if err.kind == Kind::PermissionDenied => return Ok(None),
                    read => read?,
                };
                let mut marks = None;
                if let Some(basis) = basis {
                    (marks, file.stamp) = basis.marks(&file, req.marks_full_old_line, marks::BUDGET);
                }
                Ok(Some((file, marks)))
            })
            .await?;
        let Some((file, marks)) = file else {
            return Ok(pb::ReadLocalFileResponse { kind: "no_permission".to_owned(), ..Default::default() });
        };
        let (kind, content, total_lines, truncated) = match file.content {
            LocalContent::Text { content, total_lines, truncated } => ("text", content, total_lines, truncated),
            LocalContent::Binary => ("binary", String::new(), 0, false),
            LocalContent::TooLarge => ("too_large", String::new(), 0, false),
            LocalContent::Directory => ("directory", String::new(), 0, false),
            LocalContent::Unchanged => ("unchanged", String::new(), 0, false),
        };
        Ok(pb::ReadLocalFileResponse {
            kind: kind.to_owned(),
            content,
            total_lines: wire(total_lines),
            language: file.language.to_owned(),
            truncated,
            size_bytes: wire(file.size),
            resolved_path: file.resolved_path,
            root_relative_path: file.root_relative_path,
            stamp: file.stamp,
            root_name: file.root_name,
            open_action: match file.open_action {
                OpenAction::Open => "open",
                OpenAction::Reveal => "reveal",
            }
            .to_owned(),
            marks: marks.into(),
            ..Default::default()
        })
    }

    /// Saves over the version the editor read. A retry of a save that succeeded answers as it
    /// did and writes nothing.
    pub(super) async fn write_file(
        self: Arc<Self>,
        _: Caller,
        req: pb::WriteWorkspaceFileRequest,
    ) -> RpcResult<pb::WriteWorkspaceFileResponse> {
        if req.command_id.is_empty() || req.base_version.is_empty() {
            return Err(said(Code::InvalidArgument, "command_id and base_version are required"));
        }
        let parts = [&req.workspace_id, &req.root_name, &req.path, &req.base_version, &req.content];
        let request = fingerprint(&parts.map(String::as_bytes));
        // In the change lane: a retry waits for the first attempt, and the root that is written
        // to is the one of now.
        let stamp = self
            .on_workspace(req.workspace_id, move |host, db, id| {
                let running = match host.writes.begin(&req.command_id, request).map_err(|error| rpc_error(&error))? {
                    Begun::Done(stamp) => return Ok(stamp),
                    Begun::Run(running) => running,
                };
                let workspace = host.model.get(db, id).map_err(refused)?;
                let stamp =
                    host.model.write_file(&workspace, &req.root_name, &req.path, &req.base_version, &req.content).map_err(refused)?;
                running.done(stamp.clone());
                let path = watch::clean(&req.path);
                host.watch.saved(OpenFileRef { workspace_id: id.to_owned(), root_name: req.root_name, path });
                Ok::<_, RpcError>(stamp)
            })
            .await??;
        Ok(pb::WriteWorkspaceFileResponse {
            version: stamp.version,
            size: wire(stamp.size),
            mtime_ns: stamp.mtime_ns,
            ..Default::default()
        })
    }

    pub(super) async fn find_files(
        self: Arc<Self>,
        _: Caller,
        req: pb::FindWorkspaceFilesRequest,
    ) -> RpcResult<pb::FindWorkspaceFilesResponse> {
        let limit = usize::try_from(req.limit).ok().filter(|_| req.query.len() <= QUERY_MAX_BYTES);
        let Some(limit) = limit else {
            return Err(said(Code::InvalidArgument, "limit must not be negative and query is at most 256 bytes"));
        };
        // Set when this future is dropped, so that a search nobody waits for gives its lane back.
        let abandoned = Abandoned(Arc::new(AtomicBool::new(false)));
        let stop = Arc::clone(&abandoned.0);
        let found = self
            .with_workspace(req.workspace_id, Lane::Search, move |host, ws| host.watch.find(&host.model, ws, &req.query, limit, &stop))
            .await?;
        let files = found
            .matches
            .into_iter()
            .map(|file| pb::FoundFile { root_name: file.root_name, path: file.path, ..Default::default() })
            .collect();
        Ok(pb::FindWorkspaceFilesResponse { files, truncated: found.truncated, ..Default::default() })
    }

    /// What a file held when the turn of this session that last changed it started, from the copy
    /// the turn snapshots keep in memory. It is looked up by name, so that a file that is gone is
    /// not refused: one a turn was seen to delete answers `none`. The path is confined to the root
    /// like that of a read.
    pub(super) async fn turn_baseline(
        self: Arc<Self>,
        _: Caller,
        req: pb::ReadTurnBaselineRequest,
    ) -> RpcResult<pb::ReadTurnBaselineResponse> {
        if req.session_id.is_empty() {
            return Err(said(Code::InvalidArgument, "session_id is required"));
        }
        let path = self
            .with_workspace(req.workspace_id, Lane::Files, move |host, ws| host.model.resolve_path_or_gone(ws, &req.root_name, &req.path))
            .await?;
        let Some(baselines) = self.baselines.get() else {
            return Ok(pb::ReadTurnBaselineResponse { status: "none".to_owned(), ..Default::default() });
        };
        let view = baselines(&req.session_id, &path);
        Ok(pb::ReadTurnBaselineResponse {
            status: view.status.as_str().to_owned(),
            turn_id: view.turn_id,
            content: view.content,
            file_existed: view.file_existed,
            ..Default::default()
        })
    }
}
