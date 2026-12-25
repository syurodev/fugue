//! Creating, reading, changing and deleting workspaces. Each call is one job on the storage
//! thread.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::{RpcError, RpcResult};
use fugue_storage::rusqlite::Connection;
use fugue_workspace::{Error, RootSpec, Workspace};

use super::errors::{refused, said};
use super::{view, Caller, WorkspaceHost};

/// The largest `fugue.toml` the API carries.
pub(super) const CONFIG_MAX_BYTES: usize = 256 * 1024;

pub(super) fn too_large() -> RpcError {
    said(Code::WorkspaceConfigTooLarge, "workspace configuration exceeds 256 KiB")
}

impl WorkspaceHost {
    /// Reads a workspace and the bytes of its configuration, as `GetWorkspace` does: a change
    /// that waits is announced.
    fn read(&self, db: &Connection, id: &str) -> RpcResult<(Workspace, Vec<u8>)> {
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
    pub(super) fn answer(&self, db: &Connection, caller: Caller, changed: &Workspace) -> RpcResult<pb::Workspace> {
        let (_, raw) = self.read(db, &changed.id)?;
        self.show(caller.conn, changed);
        Ok(view::workspace(changed, raw))
    }

    /// Announces a change that was made.
    pub(super) fn changed(&self, event: &'static str, workspace: &Workspace) {
        self.watch.note(workspace);
        self.publish(event, workspace);
    }

    /// Runs a change, announces it and answers with it.
    async fn change(
        self: &Arc<Self>,
        caller: Caller,
        event: &'static str,
        work: impl FnOnce(&Self, &Connection) -> Result<Workspace, Error> + Send + 'static,
    ) -> RpcResult<pb::Workspace> {
        self.on_store(move |host, db| {
            let changed = work(host, db).map_err(refused)?;
            host.changed(event, &changed);
            host.answer(db, caller, &changed)
        })
        .await
    }

    pub(super) async fn create(self: Arc<Self>, caller: Caller, req: pb::CreateWorkspaceRequest) -> RpcResult<pb::CreateWorkspaceResponse> {
        let workspace = self.change(caller, "created", move |host, db| host.model.create(db, &req.name, &[])).await?;
        Ok(pb::CreateWorkspaceResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn list(self: Arc<Self>, _: Caller, _: pb::ListWorkspacesRequest) -> RpcResult<pb::ListWorkspacesResponse> {
        self.on_store(|host, db| {
            let all = host.model.list(db).map_err(refused)?;
            all.iter().for_each(|workspace| host.watch.note(workspace));
            Ok(pb::ListWorkspacesResponse { workspaces: all.iter().map(view::summary).collect(), ..Default::default() })
        })
        .await
    }

    pub(super) async fn get(self: Arc<Self>, caller: Caller, req: pb::GetWorkspaceRequest) -> RpcResult<pb::GetWorkspaceResponse> {
        let workspace = self
            .on_store(move |host, db| {
                let (workspace, raw) = host.read(db, &req.id)?;
                host.show(caller.conn, &workspace);
                Ok(view::workspace(&workspace, raw))
            })
            .await?;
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
            .change(caller, "config_changed", move |host, db| host.model.update_config(db, &req.id, &req.raw_toml, &req.expected_hash))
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
            .change(caller, "confirmed", move |host, db| {
                let shown = host.shown(caller.conn, &req.id, &req.expected_hash);
                host.model.confirm_config(db, &req.id, &req.expected_hash, &shown)
            })
            .await?;
        Ok(pb::ConfirmWorkspaceConfigResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn reject(
        self: Arc<Self>,
        caller: Caller,
        req: pb::RejectWorkspaceConfigRequest,
    ) -> RpcResult<pb::RejectWorkspaceConfigResponse> {
        let workspace = self.change(caller, "rejected", move |host, db| host.model.reject_config(db, &req.id, &req.expected_hash)).await?;
        Ok(pb::RejectWorkspaceConfigResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn add_root(self: Arc<Self>, caller: Caller, req: pb::AddRootRequest) -> RpcResult<pb::AddRootResponse> {
        let workspace = self
            .change(caller, "root_added", move |host, db| {
                let root = RootSpec { name: req.name, path: req.path, access: req.access };
                host.model.add_root(db, &req.id, &req.expected_hash, &root)
            })
            .await?;
        Ok(pb::AddRootResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn remove_root(self: Arc<Self>, caller: Caller, req: pb::RemoveRootRequest) -> RpcResult<pb::RemoveRootResponse> {
        let workspace =
            self.change(caller, "root_removed", move |host, db| host.model.remove_root(db, &req.id, &req.expected_hash, &req.name)).await?;
        Ok(pb::RemoveRootResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn update_root(self: Arc<Self>, caller: Caller, req: pb::UpdateRootRequest) -> RpcResult<pb::UpdateRootResponse> {
        let workspace = self
            .change(caller, "root_updated", move |host, db| {
                let root = RootSpec { name: req.new_name, path: req.path, access: req.access };
                host.model.update_root(db, &req.id, &req.expected_hash, &req.name, &root)
            })
            .await?;
        Ok(pb::UpdateRootResponse { workspace: workspace.into(), ..Default::default() })
    }

    pub(super) async fn delete(self: Arc<Self>, _: Caller, req: pb::DeleteWorkspaceRequest) -> RpcResult<pb::DeleteWorkspaceResponse> {
        self.on_store(move |host, db| {
            let (mut deleted, left) = host.model.delete(db, &req.id, &req.expected_hash, &req.confirm_name).map_err(refused)?;
            host.publish("deleted", &deleted);
            // Nothing of it is watched any more.
            deleted.roots.clear();
            host.watch.note(&deleted);
            left.map_or(Ok(()), |error| Err(refused(error)))?;
            Ok(pb::DeleteWorkspaceResponse { id: req.id, ..Default::default() })
        })
        .await
    }
}
