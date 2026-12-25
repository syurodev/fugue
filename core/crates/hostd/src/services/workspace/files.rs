//! Reading, listing, saving and finding the files of the roots, and the image and baseline calls.
//! The model confines every path to a root at use; here a call only gets its workspace and runs on
//! a blocking thread.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::RpcResult;
use fugue_workspace::files::{LocalContent, OpenFileRef};
use fugue_workspace::Workspace;

use super::errors::{refused, said};
use super::{watch, Caller, WorkspaceHost};
use crate::errors::rpc_error;
use crate::services::dedup::fingerprint;

/// How long a save waits for the storage thread to give it its workspace.
const LOAD_DEADLINE: Duration = Duration::from_secs(30);
const QUERY_MAX_BYTES: usize = 256;

/// A count as the API carries it. Files are capped far below the limit.
fn wire(n: impl TryInto<i64>) -> i64 {
    n.try_into().unwrap_or(i64::MAX)
}

fn bounds(start_line: i64, end_line: i64) -> RpcResult<()> {
    match start_line < 0 || end_line < 0 {
        true => Err(said(Code::InvalidArgument, "line bounds must not be negative")),
        false => Ok(()),
    }
}

impl WorkspaceHost {
    /// The workspace as it is now.
    async fn current(self: &Arc<Self>, id: String) -> RpcResult<Workspace> {
        self.on_store(move |host, db| {
            let workspace = host.model.get(db, &id).map_err(refused)?;
            host.watch.note(&workspace);
            Ok(workspace)
        })
        .await
    }

    /// Runs `work` on the workspace `id` on a blocking thread.
    async fn with_workspace<T: Send + 'static>(
        self: &Arc<Self>,
        id: String,
        work: impl FnOnce(&Self, &Workspace) -> fugue_workspace::Result<T> + Send + 'static,
    ) -> RpcResult<T> {
        let workspace = self.current(id).await?;
        self.blocking(move |host| work(host, &workspace)).await?.map_err(refused)
    }

    pub(super) async fn read_file(
        self: Arc<Self>,
        _: Caller,
        req: pb::ReadWorkspaceFileRequest,
    ) -> RpcResult<pb::ReadWorkspaceFileResponse> {
        bounds(req.start_line, req.end_line)?;
        let read = self
            .with_workspace(req.workspace_id, move |host, ws| {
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
        let entries = self.with_workspace(req.workspace_id, move |host, ws| host.model.list_dir(ws, &req.root_name, &req.path)).await?;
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
        let image =
            self.with_workspace(req.workspace_id, move |host, ws| host.model.read_local_image(ws, &req.root_name, &req.path)).await?;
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
        let file = self
            .with_workspace(req.workspace_id, move |host, ws| {
                host.model.read_local_file(ws, &req.root_name, &req.path, req.start_line, req.end_line)
            })
            .await?;
        let (kind, content, total_lines, truncated) = match file.content {
            LocalContent::Text { content, total_lines, truncated } => ("text", content, total_lines, truncated),
            LocalContent::Binary => ("binary", String::new(), 0, false),
            LocalContent::TooLarge => ("too_large", String::new(), 0, false),
            LocalContent::Directory => ("directory", String::new(), 0, false),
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
        // Held to the end of the write, so a retry waits for the first attempt.
        let mut writes = Arc::clone(&self.writes).lock_owned().await;
        let stamp = self
            .blocking(move |host| {
                if let Some(stamp) = writes.replay(&req.command_id, &request).map_err(|error| rpc_error(&error))? {
                    return Ok(stamp);
                }
                let store = Arc::clone(&host.store);
                let (model, id) = (Arc::clone(&host.model), req.workspace_id.clone());
                // Read after the wait, so a root changed while this save queued is seen.
                let workspace = store
                    .call_blocking(LOAD_DEADLINE, move |db| Ok(model.get(db, &id)))
                    .map_err(|error| rpc_error(&Error::new(error.code(), "workspace operation failed")))?
                    .map_err(refused)?;
                let stamp =
                    host.model.write_file(&workspace, &req.root_name, &req.path, &req.base_version, &req.content).map_err(refused)?;
                writes.save(&req.command_id, request, stamp.clone());
                host.watch.saved(&OpenFileRef { workspace_id: req.workspace_id, root_name: req.root_name, path: watch::clean(&req.path) });
                Ok(stamp)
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
        let found = self.with_workspace(req.workspace_id, move |host, ws| host.watch.find(&host.model, ws, &req.query, limit)).await?;
        let files = found
            .matches
            .into_iter()
            .map(|file| pb::FoundFile { root_name: file.root_name, path: file.path, ..Default::default() })
            .collect();
        Ok(pb::FindWorkspaceFilesResponse { files, truncated: found.truncated, ..Default::default() })
    }

    /// What a file held when the turn that last changed it started. This host takes no turn
    /// snapshots yet, so every file answers `none`; the path is checked like that of a read.
    pub(super) async fn turn_baseline(
        self: Arc<Self>,
        _: Caller,
        req: pb::ReadTurnBaselineRequest,
    ) -> RpcResult<pb::ReadTurnBaselineResponse> {
        if req.session_id.is_empty() {
            return Err(said(Code::InvalidArgument, "session_id is required"));
        }
        self.with_workspace(req.workspace_id, move |host, ws| host.model.resolve_path(ws, &req.root_name, &req.path)).await?;
        Ok(pb::ReadTurnBaselineResponse { status: "none".to_owned(), ..Default::default() })
    }
}
