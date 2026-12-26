//! `LinkWorkItem`: an item named by its id, a key or a browse URL, and a link made to it by hand.
//! The port of `workitems_link.go`.
//!
//! Callers: `rpc`.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_proto::generated::fugue::workitems::v1::link_work_item_request::ItemRef;
use fugue_rpc::{RpcError, RpcResult};
use fugue_workitems::{parse_browse_url, project_from_key, validate_jira_key, LinkInput, LinkSource, LinkState};
use fugue_workspace::Workspace;

use super::rpc::refused;
use super::wire::{self, invalid};
use super::WorkItemHost;
use crate::errors::rpc_error;

fn bad_key(message: impl Into<String>) -> RpcError {
    rpc_error(&Error::new(Code::WorkitemsInvalidKey, message))
}

async fn workspace(host: &WorkItemHost, id: &str) -> RpcResult<Workspace> {
    host.workspaces.loaded_now(id).await.map_err(|err| rpc_error(&err))
}

async fn jira_item(host: &WorkItemHost, workspace_id: &str, site: &str, key: &str) -> RpcResult<String> {
    let made = host.items.get_or_create_jira_item(workspace_id, site, key).await;
    Ok(made.map_err(|err| refused("get or create jira work item", err))?.0.item_id)
}

async fn by_url(host: &WorkItemHost, workspace_id: &str, url: &str) -> RpcResult<String> {
    let Some((site, key)) = parse_browse_url(url) else {
        return Err(bad_key("invalid Jira browse URL"));
    };
    if workspace_id.trim().is_empty() {
        return Err(invalid("workspace_id is required when linking by URL"));
    }
    let configured = workspace(host, workspace_id).await?.config.jira.sites;
    if !configured.iter().any(|known| known.trim().eq_ignore_ascii_case(&site)) {
        return Err(bad_key(format!("Jira site {site} is not configured")));
    }
    jira_item(host, workspace_id, &site, &key).await
}

/// The item that has this key already, if exactly one does.
async fn existing(host: &WorkItemHost, workspace_id: &str, key: &str) -> RpcResult<Option<String>> {
    let local = host.items.find_local_by_key(workspace_id, key).await;
    let mut local = local.map_err(|err| refused("find local work item by key", err))?;
    if local.len() > 1 {
        return Err(bad_key("ambiguous local board key across workspaces; specify workspace_id"));
    }
    if let Some(found) = local.pop() {
        return Ok(Some(found.item_id));
    }
    validate_jira_key(key).map_err(|err| refused("validate jira key", err))?;
    let jira = host.items.find_jira_by_key(key).await;
    let mut jira = jira.map_err(|err| refused("find jira work item by key", err))?;
    if jira.len() > 1 {
        return Err(bad_key("key matches Jira items on multiple sites; provide the browse URL"));
    }
    Ok(jira.pop().map(|found| found.item_id))
}

async fn by_key(host: &WorkItemHost, workspace_id: &str, key: &str) -> RpcResult<String> {
    let key = key.trim();
    if let Some(found) = existing(host, workspace_id, key).await? {
        return Ok(found);
    }
    if workspace_id.trim().is_empty() {
        return Err(invalid("workspace_id is required when creating a Jira work item by key"));
    }
    let jira = workspace(host, workspace_id).await?.config.jira;
    let known = host.items.known_projects(&jira.projects).await.map_err(|err| refused("load known jira projects", err))?;
    if !known.has(project_from_key(key)) {
        return Err(bad_key("unknown Jira project; provide the browse URL or configure the project"));
    }
    let [site] = jira.sites.as_slice() else {
        return Err(bad_key("cannot determine Jira site from key; provide the browse URL"));
    };
    jira_item(host, workspace_id, site, key).await
}

pub(super) async fn link(host: Arc<WorkItemHost>, req: pb::LinkWorkItemRequest) -> RpcResult<pb::LinkWorkItemResponse> {
    let target_kind = wire::target_kind(req.target_kind.as_known())?;
    let item_id = match req.item_ref {
        Some(ItemRef::ItemId(id)) if !id.is_empty() => {
            host.items.get_work_item(&id).await.map_err(|err| refused("get work item", err))?;
            id
        }
        Some(ItemRef::Url(url)) if !url.is_empty() => by_url(&host, &req.workspace_id, &url).await?,
        Some(ItemRef::Key(key)) if !key.is_empty() => by_key(&host, &req.workspace_id, &key).await?,
        _ => return Err(invalid("one of item_id, key, or url is required")),
    };
    let input = LinkInput { item_id, target_kind, target_ref: req.target_ref, source: LinkSource::Manual, state: LinkState::Linked };
    let link = host.items.link_item(input).await.map_err(|err| refused("link work item", err))?;
    let mut response = pb::LinkWorkItemResponse::default();
    *response.link.get_or_insert_default() = wire::link(&link);
    Ok(response)
}
