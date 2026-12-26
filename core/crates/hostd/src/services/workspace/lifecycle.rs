//! Creating, reading, changing and deleting workspaces. Each call is one job of the workspace's
//! change lane.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::{RpcError, RpcResult};
use fugue_workspace::{Error, RootSpec, Workspace};

use super::errors::{refused, said};
use super::work::{self, Lane, Table};
use super::{view, Caller, WorkspaceHost};

/// The largest `fugue.toml` the API carries.
pub(super) const CONFIG_MAX_BYTES: usize = 256 * 1024;

pub(super) fn too_large() -> RpcError {
    said(Code::WorkspaceConfigTooLarge, "workspace configuration exceeds 256 KiB")
}

impl WorkspaceHost {
    /// Reads a workspace and the bytes of its configuration, as `GetWorkspace` does: a change
    /// that waits is announced.
    fn read(&self, db: &Table, id: &str) -> RpcResult<(Workspace, Vec<u8>)> {
        let (workspace, raw) = self.model.get_with_config(db, id).map_err(refused)?;
        self.watch.note(&workspace);
        if workspace.pending_confirmation {
            self.publish("pending_confirmation", &workspace);
        }
        if raw.len() > CONFIG_MAX_BYTES {
            return Err(too_large());
        }
        Ok((workspace, raw))
    }

    /// The response of a change: the workspace as the change left it, with the configuration as
    /// it is read next.
    pub(super) fn answer(&self, db: &Table, caller: Caller, changed: &Workspace) -> RpcResult<pb::Workspace> {
        let (_, raw) = self.read(db, &changed.id)?;
        self.show(caller.conn, changed);
        Ok(view::workspace(changed, raw))
    }

    /// Announces a change that was made.
    pub(super) fn changed(&self, event: &'static str, workspace: &Workspace) {
        self.watch.note(workspace);
        self.publish(event, workspace);
    }

    /// What a retry answers with, made of what a change stored; `None` when that is too large to
    /// carry, which the retry is then told.
    pub(super) fn retried(stored: Option<(Workspace, Vec<u8>)>) -> Option<pb::Workspace> {
        let carried = stored.filter(|(_, raw)| raw.len() <= CONFIG_MAX_BYTES);
        carried.map(|(workspace, raw)| view::workspace(&workspace, raw))
    }

    /// Announces what a call that failed had stored all the same, and gives it: the change stands.
    pub(super) fn stored_anyway(&self, db: &Table, event: &'static str) -> Option<(Workspace, Vec<u8>)> {
        db.take_stored().inspect(|(stored, _)| self.changed(event, stored))
    }

    /// Runs a change of the workspace `id`, announces it and answers with it.
    async fn change(
        self: &Arc<Self>,
        caller: Caller,
        event: &'static str,
        id: String,
        work: impl FnOnce(&Self, &Table, &str) -> Result<Workspace, Error> + Send + 'static,
    ) -> RpcResult<pb::Workspace> {
        self.on_workspace(id, move |host, db, id| {
            let changed = work(host, db, id).map_err(|error| {
                host.stored_anyway(db, event);
                refused(error)
            })?;
            host.changed(event, &changed);
            host.answer(db, caller, &changed)
        })
        .await?
    }

    pub(super) async fn create(self: Arc<Self>, caller: Caller, req: pb::CreateWorkspaceRequest) -> RpcResult<pb::CreateWorkspaceResponse> {
        // Creates run one at a time, so that a file system that hangs holds one thread of them.
        let (host, db) = (Arc::clone(&self), Table::new(&self.store));
        let workspace = self
            .work
            .run("", Lane::Change, self.wait, move || {
                let id = host.model.new_workspace_id().map_err(refused)?;
                // Others can see the workspace once it is recorded: what they do to it waits until
                // it is announced.
                let _new = host.work.claim(id.as_str()).ok_or_else(|| said(Code::Internal, "workspace operation failed"))?;
                let created = host.model.create_as(&db, id, &req.name, &[]).map_err(|error| {
                    host.stored_anyway(&db, "created");
                    refused(error)
                })?;
                let answer = host.answer(&db, caller, &created);
                host.changed("created", &created);
                answer
            })
            .await??;
        Ok(pb::CreateWorkspaceResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn list(self: Arc<Self>, _: Caller, _: pb::ListWorkspacesRequest) -> RpcResult<pb::ListWorkspacesResponse> {
        let all = self.all().await.map_err(refused)?;
        Ok(pb::ListWorkspacesResponse { workspaces: all.iter().map(|workspace| view::summary(workspace)).collect(), ..Default::default() })
    }

    pub(super) async fn get(self: Arc<Self>, caller: Caller, req: pb::GetWorkspaceRequest) -> RpcResult<pb::GetWorkspaceResponse> {
        let workspace = self
            .on_workspace(req.id, move |host, db, id| {
                let (workspace, raw) = host.read(db, id)?;
                host.show(caller.conn, &workspace);
                Ok::<_, RpcError>(view::workspace(&workspace, raw))
            })
            .await??;
        Ok(pb::GetWorkspaceResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn update(
        self: Arc<Self>,
        caller: Caller,
        req: pb::UpdateWorkspaceConfigRequest,
    ) -> RpcResult<pb::UpdateWorkspaceConfigResponse> {
        if req.raw_toml.len() > CONFIG_MAX_BYTES {
            return Err(too_large());
        }
        let workspace = self
            .change(caller, "config_changed", req.id, move |host, db, id| {
                host.model.update_config(db, id, &req.raw_toml, &req.expected_hash)
            })
            .await?;
        Ok(pb::UpdateWorkspaceConfigResponse { workspace: workspace.into(), ..Default::default() })
    }

    /// Accepts exactly the changes this connection was shown: one that was shown none, or those
    /// of another configuration, confirms nothing that changes the policy.
    pub(super) async fn confirm(
        self: Arc<Self>,
        caller: Caller,
        req: pb::ConfirmWorkspaceConfigRequest,
    ) -> RpcResult<pb::ConfirmWorkspaceConfigResponse> {
        let workspace = self
            .change(caller, "confirmed", req.id, move |host, db, id| {
                let shown = host.shown(caller.conn, id, &req.expected_hash);
                host.model.confirm_config(db, id, &req.expected_hash, &shown)
            })
            .await?;
        Ok(pb::ConfirmWorkspaceConfigResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn reject(
        self: Arc<Self>,
        caller: Caller,
        req: pb::RejectWorkspaceConfigRequest,
    ) -> RpcResult<pb::RejectWorkspaceConfigResponse> {
        let workspace =
            self.change(caller, "rejected", req.id, move |host, db, id| host.model.reject_config(db, id, &req.expected_hash)).await?;
        Ok(pb::RejectWorkspaceConfigResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn add_root(self: Arc<Self>, caller: Caller, req: pb::AddRootRequest) -> RpcResult<pb::AddRootResponse> {
        let workspace = self
            .change(caller, "root_added", req.id, move |host, db, id| {
                let root = RootSpec { name: req.name, path: req.path, access: req.access };
                host.model.add_root(db, id, &req.expected_hash, &root)
            })
            .await?;
        Ok(pb::AddRootResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn remove_root(self: Arc<Self>, caller: Caller, req: pb::RemoveRootRequest) -> RpcResult<pb::RemoveRootResponse> {
        let workspace = self
            .change(caller, "root_removed", req.id, move |host, db, id| host.model.remove_root(db, id, &req.expected_hash, &req.name))
            .await?;
        Ok(pb::RemoveRootResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn update_root(self: Arc<Self>, caller: Caller, req: pb::UpdateRootRequest) -> RpcResult<pb::UpdateRootResponse> {
        let workspace = self
            .change(caller, "root_updated", req.id, move |host, db, id| {
                let root = RootSpec { name: req.new_name, path: req.path, access: req.access };
                host.model.update_root(db, id, &req.expected_hash, &req.name, &root)
            })
            .await?;
        Ok(pb::UpdateRootResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn delete(self: Arc<Self>, _: Caller, req: pb::DeleteWorkspaceRequest) -> RpcResult<pb::DeleteWorkspaceResponse> {
        // A large tree takes long to remove; the deletion is announced before that.
        let wait = self.wait * 4;
        self.try_on_workspace(req.id, wait, move |host, db, id| {
            let removal = host.model.delete_record(db, id, &req.expected_hash, &req.confirm_name).map_err(refused)?;
            host.publish("deleted", &removal.workspace);
            // Nothing of it is watched any more.
            host.watch.forget(id);
            let (_, left) = removal.remove();
            left.map_or(Ok(()), |error| Err(refused(error)))?;
            Ok::<_, RpcError>(pb::DeleteWorkspaceResponse { id: id.to_owned(), ..Default::default() })
        })
        .await?
        .ok_or_else(work::too_long)?
    }
}
