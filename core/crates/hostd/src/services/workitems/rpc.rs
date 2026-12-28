//! The calls of `fugue.workitems.v1.WorkItemService`: the port of `workitems_handler.go` and of
//! `workitems_service.go`.
//!
//! Who may call: every call needs the lease of a client of this machine, read before the request
//! is looked at. A vendor's processes get none, so an agent cannot reach these calls.

use std::future::Future;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_proto::generated::fugue::pulls::v1 as pulls;
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_rpc::{CallContext, RpcError, RpcMessage, RpcResult, RpcRouter};
use fugue_workitems::{DismissInput, Failure, LinkState, LinkTargetKind, ListFilter, WorkItem, WorkItemSummary};

use super::wire;
use super::{create, link, roots, WorkItemHost};
use crate::errors::{refusal, rpc_error};
use crate::services::transcript::Masker;
use crate::services::Core;

const SERVICE: &str = "fugue.workitems.v1.WorkItemService";
const PULLS_SERVICE: &str = "fugue.pulls.v1.SessionPullService";
/// `MemoryRequestMaxBytes`, which the Go host gives this service too.
const REQUEST_MAX_BYTES: usize = 256 * 1024;
/// How often an answer is read while the vault or the masked values keep changing under it.
const READ_ATTEMPTS: usize = 3;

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
    let router = unary(router, core, host, "RefreshWorkItems", refresh)?;
    let router = unary(router, core, host, "RestoreWorkItem", restore)?;
    pulls_route(router, core, host)
}

/// `fugue.pulls.v1.SessionPullService`: the Rust host's own, with the same rule of who may call.
fn pulls_route(router: RpcRouter, core: &Arc<Core>, host: &Arc<WorkItemHost>) -> RpcResult<RpcRouter> {
    let (core, host) = (Arc::clone(core), Arc::clone(host));
    let router = router.route_unary(PULLS_SERVICE, "ListSessionPulls", move |ctx, req: pulls::ListSessionPullsRequest| {
        let (core, host) = (Arc::clone(&core), Arc::clone(&host));
        async move {
            leased(&core, &ctx)?;
            host.pulls.list(&req.session_id, req.refresh).await
        }
    });
    router.with_message_limit(PULLS_SERVICE, "ListSessionPulls", REQUEST_MAX_BYTES)
}

pub(super) async fn list(host: Arc<WorkItemHost>, req: pb::ListWorkItemsRequest) -> RpcResult<pb::ListWorkItemsResponse> {
    let filter = ListFilter {
        status_category: wire::status(req.status_category.as_known())?,
        view: wire::view(req.view.as_known())?,
        workspace_id: req.workspace_id,
        include_archived: req.include_archived,
        cursor: req.cursor,
        // None and a negative one ask for the usual page.
        limit: usize::try_from(req.limit).unwrap_or_default(),
    };
    let under = host.vault.snapshot();
    let page = host.items.list_work_items_page(filter).await.map_err(|err| refused("list work items", err))?;
    let mask = host.mask().await;
    let items = summaries(&host, &under, &*mask, &page.items);
    let reader = host.prs.reader();
    Ok(pb::ListWorkItemsResponse {
        items,
        next_cursor: page.next_cursor,
        pr_reader_state: wire::reader(reader).into(),
        pr_reader_hint: reader.hint().to_owned(),
        ..Default::default()
    })
}

/// The items of a page, with one look at the vault for all of them: a lock while a later one is
/// masked seals the earlier ones too.
pub(super) fn summaries(
    host: &WorkItemHost,
    under: &fugue_vault::Snapshot,
    mask: &dyn Masker,
    items: &[WorkItemSummary],
) -> Vec<pb::WorkItemSummary> {
    host.masked(under, mask, |mask| {
        let shown = items.iter().map(|item| {
            let mut out = wire::summary(item, mask);
            out.pull_requests = host.pull_requests(&item.item_id, mask);
            out
        });
        shown.collect::<Vec<_>>()
    })
}

pub(super) async fn refresh(host: Arc<WorkItemHost>, req: pb::RefreshWorkItemsRequest) -> RpcResult<pb::RefreshWorkItemsResponse> {
    let out = host.prs.schedule(req.item_ids).map_err(wire::invalid)?;
    Ok(pb::RefreshWorkItemsResponse {
        scheduled: out.scheduled,
        skipped_fresh: out.skipped_fresh,
        pr_reader_state: wire::reader(out.reader).into(),
        pr_reader_hint: out.reader.hint().to_owned(),
        ..Default::default()
    })
}

pub(super) async fn get(host: Arc<WorkItemHost>, req: pb::GetWorkItemRequest) -> RpcResult<pb::GetWorkItemResponse> {
    let under = host.vault.snapshot();
    let plans = |sessions| session_plans(&host, sessions);
    let (item, plans) = read_with_plans(&host, &req.item_id, plans).await?;
    let mask = host.mask().await;
    let message = host.masked(&under, &*mask, |mask| {
        let mut out = wire::item(&item, mask);
        out.pull_requests = host.pull_requests(&item.item_id, mask);
        out.session_plans = plans;
        out
    });
    let reader = host.prs.reader();
    let mut response = pb::GetWorkItemResponse {
        pr_reader_state: wire::reader(reader).into(),
        pr_reader_hint: reader.hint().to_owned(),
        ..Default::default()
    };
    *response.item.get_or_insert_default() = message;
    Ok(response)
}

/// Reads an item, then what `plans` makes of the sessions linked to it, all under one state of the
/// vault and one set of masked values: a value stored while a later plan is read would stay
/// readable in an earlier one. When either changed, all is read again, and an answer that does not
/// hold still carries no plan. Plan steps are all that is masked here, as in Go.
async fn read_with_plans<F>(host: &WorkItemHost, id: &str, plans: impl Fn(Vec<String>) -> F) -> RpcResult<(WorkItem, Vec<pb::SessionPlan>)>
where
    F: Future<Output = Vec<pb::SessionPlan>>,
{
    let read = || async { host.items.get_work_item(id).await.map_err(|err| refused("get work item", err)) };
    let state = || (host.vault.snapshot(), host.transcripts.mask_generation());
    for _ in 0..READ_ATTEMPTS {
        let under = state();
        let item = read().await?;
        let made = plans(linked_sessions(&item)).await;
        if state() == under {
            return Ok((item, made));
        }
    }
    Ok((read().await?, Vec::new()))
}

/// The sessions whose plans an answer shows: the linked ones, none of a locked item.
fn linked_sessions(item: &WorkItem) -> Vec<String> {
    if item.vault_locked {
        return Vec::new();
    }
    let linked = item.links.iter().filter(|link| link.target_kind == LinkTargetKind::Session && link.state == LinkState::Linked);
    linked.map(|link| link.target_ref.clone()).collect()
}

/// The latest plan of each session. One that cannot be read is left out.
async fn session_plans(host: &WorkItemHost, sessions: Vec<String>) -> Vec<pb::SessionPlan> {
    let mut plans = Vec::new();
    for session in sessions {
        if let Ok(Some(plan)) = host.transcripts.latest_plan(&session).await {
            plans.push(wire::plan(&session, plan));
        }
    }
    plans
}

pub(super) async fn dismiss(host: Arc<WorkItemHost>, req: pb::DismissLinkRequest) -> RpcResult<pb::DismissLinkResponse> {
    let target_kind = wire::target_kind(req.target_kind.as_known())?;
    let input = DismissInput { item_id: req.item_id, target_kind, target_ref: req.target_ref };
    let link = host.items.dismiss_link(input).await.map_err(|err| refused("dismiss link", err))?;
    if link.target_kind == LinkTargetKind::Pr {
        host.prs.forget(&link.item_id, &link.target_ref);
    }
    let mut response = pb::DismissLinkResponse::default();
    *response.link.get_or_insert_default() = wire::link(&link);
    Ok(response)
}

/// A response that carries the item a change left.
macro_rules! changed {
    ($host:expr, $response:ty, $result:expr, $action:literal) => {{
        let under = $host.vault.snapshot();
        let item = $result.await.map_err(|err| refused($action, err))?;
        let mut response = <$response>::default();
        let mask = $host.mask().await;
        *response.item.get_or_insert_default() = $host.masked(&under, &*mask, |mask| wire::item(&item, mask));
        Ok(response)
    }};
}

async fn update_steps(host: Arc<WorkItemHost>, req: pb::UpdateStepsRequest) -> RpcResult<pb::UpdateStepsResponse> {
    let steps = req.steps.into_iter().map(wire::step_input).collect();
    changed!(host, pb::UpdateStepsResponse, host.items.update_steps(&req.item_id, req.expected_revision, steps), "update steps")
}

async fn update_note(host: Arc<WorkItemHost>, req: pb::UpdateNoteRequest) -> RpcResult<pb::UpdateNoteResponse> {
    let under = host.vault.snapshot();
    let note = host.items.update_note(&req.item_id, req.expected_revision, req.markdown).await;
    let note = note.map_err(|err| refused("update note", err))?;
    let mask = host.mask().await;
    let mut response = pb::UpdateNoteResponse::default();
    *response.note.get_or_insert_default() = host.masked(&under, &*mask, |_| wire::note(&note));
    Ok(response)
}

pub(super) async fn set_status(host: Arc<WorkItemHost>, req: pb::SetLocalStatusRequest) -> RpcResult<pb::SetLocalStatusResponse> {
    let status = wire::required_status(req.status_category.as_known())?;
    changed!(host, pb::SetLocalStatusResponse, host.items.set_local_status(&req.item_id, req.expected_revision, status), "set local status")
}

async fn archive(host: Arc<WorkItemHost>, req: pb::ArchiveWorkItemRequest) -> RpcResult<pb::ArchiveWorkItemResponse> {
    changed!(host, pb::ArchiveWorkItemResponse, host.items.archive_work_item(&req.item_id, req.expected_revision), "archive work item")
}

async fn restore(host: Arc<WorkItemHost>, req: pb::RestoreWorkItemRequest) -> RpcResult<pb::RestoreWorkItemResponse> {
    changed!(host, pb::RestoreWorkItemResponse, host.items.restore_work_item(&req.item_id, req.expected_revision), "restore work item")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use fugue_proto::generated::fugue::secrets::v1 as secretspb;
    use fugue_workitems::{CreateLocalInput, LinkInput, LinkSource};

    use super::*;
    use crate::services::served::{store_plan, Client, Host, Setup};

    /// A host with an unlocked vault, its app, and an item linked to the session `s-1`.
    async fn linked() -> (Host, Client, WorkItemHost, String) {
        let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
        let app = host.app().await;
        host.unlock(&app).await;
        let work = super::super::unregistered(&host.core);
        let input = CreateLocalInput { workspace_id: "w".to_owned(), title: "Sealed".to_owned(), ..CreateLocalInput::default() };
        let id = work.items.create_local_item(input).await.unwrap().item_id;
        let link = LinkInput {
            item_id: id.clone(),
            target_kind: LinkTargetKind::Session,
            target_ref: "s-1".to_owned(),
            source: LinkSource::Manual,
            state: LinkState::Linked,
        };
        work.items.link_item(link).await.unwrap();
        (host, app, work, id)
    }

    async fn store_secret(app: &Client, number: usize, value: &str) {
        let put = secretspb::PutSecretRequest {
            command_id: format!("p{number}"),
            scope_kind: secretspb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL.into(),
            name: format!("token-{number}"),
            value: value.as_bytes().to_vec(),
            ..Default::default()
        };
        app.put_secret(put).await.unwrap();
    }

    #[tokio::test]
    async fn a_lock_while_the_plans_are_read_drops_them_and_the_sealed_fields() {
        let (host, _app, work, id) = linked().await;
        let plan_of = |sessions: Vec<String>| sessions.iter().map(|_| pb::SessionPlan::default()).collect::<Vec<_>>();
        let (item, plans) = read_with_plans(&work, &id, |sessions| async move { plan_of(sessions) }).await.unwrap();
        assert_eq!((item.vault_locked, item.title.as_str(), plans.len()), (false, "Sealed", 1));

        let locking = |sessions| {
            let vault = &host.core.vault;
            async move {
                vault.lock();
                plan_of(sessions)
            }
        };
        let (item, plans) = read_with_plans(&work, &id, locking).await.unwrap();
        assert_eq!((item.vault_locked, item.title.as_str(), plans.len()), (true, "", 0));
        host.stop().await;
    }

    #[tokio::test]
    async fn a_value_stored_while_the_plans_are_read_is_masked_in_them() {
        let (host, app, work, id) = linked().await;
        let value = "plum-orchard-seven";
        store_plan(&host, "s-1", &["read", &format!("use {value}")]).await;
        let shown = |plans: &[pb::SessionPlan]| plans[0].steps[1].text.contains(value);
        // Once before, so that the values of this unlock are read.
        let (_, plans) = read_with_plans(&work, &id, |sessions| session_plans(&work, sessions)).await.unwrap();
        assert!(shown(&plans), "not a secret yet");

        let reads = AtomicUsize::new(0);
        let storing = |sessions| {
            let (work, app, reads) = (&work, &app, &reads);
            async move {
                let made = session_plans(work, sessions).await;
                if reads.fetch_add(1, Ordering::SeqCst) == 0 {
                    store_secret(app, 1, value).await;
                }
                made
            }
        };
        let (_, plans) = read_with_plans(&work, &id, storing).await.unwrap();
        assert!(!shown(&plans));
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        host.stop().await;
    }

    #[tokio::test]
    async fn plans_that_never_hold_still_are_left_out() {
        let (host, app, work, id) = linked().await;
        store_plan(&host, "s-1", &["read"]).await;
        let reads = AtomicUsize::new(0);
        let storing = |sessions| {
            let (work, app, reads) = (&work, &app, &reads);
            async move {
                let number = reads.fetch_add(1, Ordering::SeqCst);
                store_secret(app, number, &format!("stored-value-{number}")).await;
                session_plans(work, sessions).await
            }
        };
        let (item, plans) = read_with_plans(&work, &id, storing).await.unwrap();
        assert_eq!((item.title.as_str(), plans.len(), reads.load(Ordering::SeqCst)), ("Sealed", 0, READ_ATTEMPTS));
        host.stop().await;
    }
}
