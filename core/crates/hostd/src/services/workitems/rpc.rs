//! The calls of `fugue.workitems.v1.WorkItemService`: the port of `workitems_handler.go` and of
//! `workitems_service.go`. `RefreshWorkItems` is not registered: the host reads no pull request.
//!
//! Who may call: every call needs the lease of a client of this machine, read before the request
//! is looked at. A vendor's processes get none, so an agent cannot reach these calls.

use std::future::Future;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_rpc::{CallContext, RpcError, RpcMessage, RpcResult, RpcRouter};
use fugue_workitems::{DismissInput, Failure, LinkState, LinkTargetKind, ListFilter, WorkItem};

use super::wire;
use super::{create, link, roots, WorkItemHost};
use crate::errors::{refusal, rpc_error};
use crate::services::Core;

const SERVICE: &str = "fugue.workitems.v1.WorkItemService";
/// `MemoryRequestMaxBytes`, which the Go host gives this service too.
const REQUEST_MAX_BYTES: usize = 256 * 1024;

/// Every client of this machine may call: the local principals of the Go host.
fn leased(core: &Core, ctx: &CallContext) -> RpcResult<()> {
    let conn_id = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    core.state.require_leased(conn_id).map(drop)
}

/// What a client is told when the store refuses: the sentence names the call, as the Go host's
/// does, and the code is the store's.
pub(super) fn refused(action: &'static str, failure: Failure) -> RpcError {
    let detail = ErrorDetail { current_revision: failure.current_revision.unwrap_or_default(), ..Default::default() };
    refusal(&Error::wrap(failure.code(), action, failure.error), detail)
}

fn unary<Req, Res, F, Fut>(router: RpcRouter, core: &Arc<Core>, host: &Arc<WorkItemHost>, method: &str, handler: F) -> RpcResult<RpcRouter>
where
    Req: RpcMessage,
    Res: RpcMessage,
    F: Fn(Arc<WorkItemHost>, Req) -> Fut + Copy + Send + Sync + 'static,
    Fut: Future<Output = RpcResult<Res>> + Send + 'static,
{
    let (core, host) = (Arc::clone(core), Arc::clone(host));
    let router = router.route_unary(SERVICE, method, move |ctx, req: Req| {
        let (core, host) = (Arc::clone(&core), Arc::clone(&host));
        async move {
            leased(&core, &ctx)?;
            handler(host, req).await
        }
    });
    router.with_message_limit(SERVICE, method, REQUEST_MAX_BYTES)
}

pub(super) fn routes(router: RpcRouter, core: &Arc<Core>, host: &Arc<WorkItemHost>) -> RpcResult<RpcRouter> {
    let router = unary(router, core, host, "ListWorkItems", list)?;
    let router = unary(router, core, host, "GetWorkItem", get)?;
    let router = unary(router, core, host, "CreateLocalWorkItem", create::create)?;
    let router = unary(router, core, host, "LinkWorkItem", link::link)?;
    let router = unary(router, core, host, "DismissLink", dismiss)?;
    let router = unary(router, core, host, "SetWorkItemRoots", roots::set)?;
    let router = unary(router, core, host, "UpdateSteps", update_steps)?;
    let router = unary(router, core, host, "UpdateNote", update_note)?;
    let router = unary(router, core, host, "SetLocalStatus", set_status)?;
    let router = unary(router, core, host, "ArchiveWorkItem", archive)?;
    unary(router, core, host, "RestoreWorkItem", restore)
}

async fn list(host: Arc<WorkItemHost>, req: pb::ListWorkItemsRequest) -> RpcResult<pb::ListWorkItemsResponse> {
    let filter = ListFilter {
        status_category: wire::status(req.status_category.as_known())?,
        view: wire::view(req.view.as_known())?,
        workspace_id: req.workspace_id,
        include_archived: req.include_archived,
        cursor: req.cursor,
        // None and a negative one ask for the usual page.
        limit: usize::try_from(req.limit).unwrap_or_default(),
    };
    let page = host.items.list_work_items_page(filter).await.map_err(|err| refused("list work items", err))?;
    let items = page.items.iter().map(wire::summary).collect();
    Ok(pb::ListWorkItemsResponse { items, next_cursor: page.next_cursor, ..Default::default() })
}

async fn get(host: Arc<WorkItemHost>, req: pb::GetWorkItemRequest) -> RpcResult<pb::GetWorkItemResponse> {
    let read = || async { host.items.get_work_item(&req.item_id).await.map_err(|err| refused("get work item", err)) };
    let epoch = host.vault.snapshot();
    let mut item = read().await?;
    let mut plans = session_plans(&host, &item).await;
    // A lock while the plans were read: nothing that was opened before it leaves.
    if host.vault.snapshot() != epoch {
        (item, plans) = (read().await?, Vec::new());
    }
    let mut message = wire::item(&item);
    message.session_plans = plans;
    let mut response = pb::GetWorkItemResponse::default();
    *response.item.get_or_insert_default() = message;
    Ok(response)
}

/// The latest plan of each session that is linked to the item. One that cannot be read is left
/// out.
async fn session_plans(host: &WorkItemHost, item: &WorkItem) -> Vec<pb::SessionPlan> {
    let mut plans = Vec::new();
    if item.vault_locked {
        return plans;
    }
    let linked = item.links.iter().filter(|link| link.target_kind == LinkTargetKind::Session && link.state == LinkState::Linked);
    for link in linked {
        if let Ok(Some(plan)) = host.transcripts.latest_plan(&link.target_ref).await {
            plans.push(wire::plan(&link.target_ref, plan));
        }
    }
    plans
}

async fn dismiss(host: Arc<WorkItemHost>, req: pb::DismissLinkRequest) -> RpcResult<pb::DismissLinkResponse> {
    let target_kind = wire::target_kind(req.target_kind.as_known())?;
    let input = DismissInput { item_id: req.item_id, target_kind, target_ref: req.target_ref };
    let link = host.items.dismiss_link(input).await.map_err(|err| refused("dismiss link", err))?;
    let mut response = pb::DismissLinkResponse::default();
    *response.link.get_or_insert_default() = wire::link(&link);
    Ok(response)
}

/// A response that carries the item a change left.
macro_rules! changed {
    ($response:ty, $result:expr, $action:literal) => {{
        let item = $result.await.map_err(|err| refused($action, err))?;
        let mut response = <$response>::default();
        *response.item.get_or_insert_default() = wire::item(&item);
        Ok(response)
    }};
}

async fn update_steps(host: Arc<WorkItemHost>, req: pb::UpdateStepsRequest) -> RpcResult<pb::UpdateStepsResponse> {
    let steps = req.steps.into_iter().map(wire::step_input).collect();
    changed!(pb::UpdateStepsResponse, host.items.update_steps(&req.item_id, req.expected_revision, steps), "update steps")
}

async fn update_note(host: Arc<WorkItemHost>, req: pb::UpdateNoteRequest) -> RpcResult<pb::UpdateNoteResponse> {
    let note = host.items.update_note(&req.item_id, req.expected_revision, req.markdown).await;
    let mut response = pb::UpdateNoteResponse::default();
    *response.note.get_or_insert_default() = wire::note(&note.map_err(|err| refused("update note", err))?);
    Ok(response)
}

async fn set_status(host: Arc<WorkItemHost>, req: pb::SetLocalStatusRequest) -> RpcResult<pb::SetLocalStatusResponse> {
    let status = wire::required_status(req.status_category.as_known())?;
    changed!(pb::SetLocalStatusResponse, host.items.set_local_status(&req.item_id, req.expected_revision, status), "set local status")
}

async fn archive(host: Arc<WorkItemHost>, req: pb::ArchiveWorkItemRequest) -> RpcResult<pb::ArchiveWorkItemResponse> {
    changed!(pb::ArchiveWorkItemResponse, host.items.archive_work_item(&req.item_id, req.expected_revision), "archive work item")
}

async fn restore(host: Arc<WorkItemHost>, req: pb::RestoreWorkItemRequest) -> RpcResult<pb::RestoreWorkItemResponse> {
    changed!(pb::RestoreWorkItemResponse, host.items.restore_work_item(&req.item_id, req.expected_revision), "restore work item")
}
