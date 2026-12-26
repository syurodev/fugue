//! `SetWorkItemRoots`: the whole list is checked, the roots the workspace lacks are added to it
//! through the workspace service, and then the item gets the names. The port of
//! `workitems_roots.go`. A root that was added stays when a later step fails.
//!
//! Callers: `rpc`.

use std::collections::HashSet;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_rpc::{RpcError, RpcResult};
use fugue_workitems::{Failure, MAX_ROOTS, MAX_ROOT_NAME_BYTES};
use fugue_workspace::{RootSpec, Workspace};

use super::rpc::refused;
use super::wire::{self, invalid};
use super::WorkItemHost;
use crate::errors::rpc_error;

fn not_in_workspace(name: &str) -> RpcError {
    rpc_error(&Error::new(Code::WorkitemsRootNotInWorkspace, format!("root {name} is not in the work item's workspace")))
}

/// A root the workspace lacks, as it is to be added.
fn missing(name: String, path: &str, access: &str) -> RpcResult<RootSpec> {
    let path = path.trim();
    if path.is_empty() {
        return Err(not_in_workspace(&name));
    }
    if !path.starts_with('/') {
        return Err(invalid(&format!("missing root {name} requires an absolute path")));
    }
    let access = match access.trim() {
        "" => "rw",
        access @ ("ro" | "rw") => access,
        _ => return Err(invalid("root access must be ro or rw")),
    };
    Ok(RootSpec { name, path: path.to_owned(), access: access.to_owned() })
}

/// The names the item gets, and the roots to add first.
fn checked(workspace: &Workspace, inputs: &[pb::WorkItemRootInput]) -> RpcResult<(Vec<String>, Vec<RootSpec>)> {
    // What the store would refuse is refused before anything is added to the workspace.
    if inputs.len() > MAX_ROOTS || inputs.iter().any(|input| input.root_name.trim().len() > MAX_ROOT_NAME_BYTES) {
        let failure = Failure::from(Error::new(Code::InvalidArgument, "too many roots or too long a root name"));
        return Err(refused("set work item roots", failure));
    }
    let existing: HashSet<&str> = workspace.roots.iter().map(|root| root.name.as_str()).collect();
    let mut seen = HashSet::new();
    let (mut names, mut add) = (Vec::with_capacity(inputs.len()), Vec::new());
    for input in inputs {
        let name = input.root_name.trim();
        if name.is_empty() {
            return Err(invalid("root_name is required"));
        }
        if !seen.insert(name) {
            return Err(invalid(&format!("duplicate root_name: {name}")));
        }
        names.push(name.to_owned());
        if !existing.contains(name) {
            add.push(missing(name.to_owned(), &input.path, &input.access)?);
        }
    }
    Ok((names, add))
}

pub(super) async fn set(host: Arc<WorkItemHost>, req: pb::SetWorkItemRootsRequest) -> RpcResult<pb::SetWorkItemRootsResponse> {
    let item = host.items.get_work_item(&req.item_id).await.map_err(|err| refused("get work item", err))?;
    // Before the workspace is touched: a stale caller adds nothing to it.
    if item.revision != req.expected_revision {
        return Err(rpc_error(&Error::new(Code::WorkitemsRevisionConflict, "work item revision conflict")));
    }
    let workspace = host.workspaces.loaded_now(&item.workspace_id).await.map_err(|err| rpc_error(&err))?;
    let (names, add) = checked(&workspace, &req.roots)?;
    let mut hash = workspace.config_hash;
    for root in add {
        let action = format!("add root {}", root.name);
        let added = host.workspaces.add_item_root(&item.workspace_id, hash, root).await;
        hash = added.map_err(|err| rpc_error(&Error::wrap(err.code(), action, err)))?.config_hash;
    }
    let under = host.vault.snapshot();
    let updated = host.items.set_roots(&req.item_id, req.expected_revision, names).await;
    let updated = updated.map_err(|err| refused("set work item roots", err))?;
    let mut response = pb::SetWorkItemRootsResponse::default();
    let mask = host.mask().await;
    *response.item.get_or_insert_default() = host.masked(&under, &*mask, |mask| wire::item(&updated, mask));
    Ok(response)
}
