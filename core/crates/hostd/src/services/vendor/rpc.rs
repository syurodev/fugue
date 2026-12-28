//! `fugue.vendors.v1.VendorService`: the methods served so far; every other one of the service
//! answers `unimplemented`. A caller is a leased local client, never a process of a vendor's own
//! tree: `Hello` refuses those.

use std::future::Future;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::is_uuid;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_rpc::{CallContext, RpcError, RpcResult, RpcRouter};
use fugue_vendor_contract::{Attachment, MAX_ATTACHMENT_TOTAL_BYTES};

use super::failure::Failed;
use super::ops::{Message, Target};
use super::start::Profile;
use super::view::View;
use super::{composer, rpc_controls, rpc_listing, tree, VendorSessions};
use crate::errors::rpc_error;
use crate::services::Core;
use crate::state::HostState;

pub(super) const SERVICE: &str = "fugue.vendors.v1.VendorService";
/// One vendor request; a `Send` carries every attachment of a turn and the prompt around them.
pub(super) const REQUEST_MAX_BYTES: usize = 1 << 20;
pub(super) const INPUT_MAX_BYTES: usize = MAX_ATTACHMENT_TOTAL_BYTES + REQUEST_MAX_BYTES;

/// Registers one unary method of the service: admission, the work, and a logged refusal.
macro_rules! unary {
    ($core:expr, $host:expr, $router:expr, $method:literal, $request:ty,
     |$service:ident, $req:ident| $operation:literal, $ids:expr, $work:expr) => {{
        let (state, shared) = (std::sync::Arc::clone(&$core.state), std::sync::Arc::clone($host));
        $router.route_unary(SERVICE, $method, move |ctx, $req: $request| {
            let (state, $service) = (std::sync::Arc::clone(&state), std::sync::Arc::clone(&shared));
            async move {
                let (ids, caller) = ($ids, std::sync::Arc::clone(&$service));
                answered(state, caller, ctx, $operation, ids, async move { $work }).await
            }
        })
    }};
}

fn profile(profile: &pb::SessionProfile) -> Profile {
    Profile {
        model: profile.model.clone(),
        effort: profile.effort.clone(),
        resume_session_id: profile.resume_session_id.clone(),
        permission_mode: profile.permission_mode.clone(),
    }
}

fn admit(state: &HostState, ctx: &CallContext) -> RpcResult<()> {
    let conn = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    state.require_leased(conn).map(drop)
}

/// An id a client sent reaches the log only in the shape the host gives ids.
pub(super) fn logged(name: &str, id: &str) -> String {
    if is_uuid(id) {
        format!(" {name}={id}")
    } else {
        String::new()
    }
}

pub(super) fn status(done: bool) -> pb::OperationStatus {
    if done {
        pb::OperationStatus::OPERATION_STATUS_DONE
    } else {
        pb::OperationStatus::OPERATION_STATUS_PENDING
    }
}

fn session(view: &View) -> pb::VendorSession {
    view.proto()
}

/// Runs a call of a leased client and logs a refusal with its code, never its content.
pub(super) async fn answered<T>(
    state: Arc<HostState>,
    service: Arc<VendorSessions>,
    ctx: CallContext,
    operation: &'static str,
    ids: String,
    work: impl Future<Output = Result<T, Failed>>,
) -> RpcResult<T> {
    admit(&state, &ctx)?;
    work.await.map_err(|failed| -> RpcError {
        service.refused(operation, &ids, &failed);
        failed.rpc()
    })
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>, service: &Arc<VendorSessions>) -> RpcResult<RpcRouter> {
    let router = unary!(
        core,
        service,
        router,
        "StartSession",
        pb::StartSessionRequest,
        |s, req| "start",
        logged("workspace_id", &req.workspace_id),
        {
            let vendor = match req.vendor.as_known() {
                Some(pb::Vendor::VENDOR_CLAUDE) => "claude",
                _ => "",
            };
            let target = Target { workspace_id: req.workspace_id, root_name: req.root_name, profile: profile(&req.profile) };
            let view = s.start_command(&req.command_id, vendor, target).await?;
            Ok(pb::StartSessionResponse { session: session(&view).into(), ..Default::default() })
        }
    );
    let router = unary!(
        core,
        service,
        router,
        "ResumeSession",
        pb::ResumeSessionRequest,
        |s, req| "resume",
        logged("session_id", &req.session_id),
        {
            let target = Target { workspace_id: req.workspace_id, root_name: req.root_name, profile: profile(&req.profile) };
            let view = s.resume_command(&req.command_id, &req.session_id, target).await?;
            Ok(pb::ResumeSessionResponse { session: session(&view).into(), ..Default::default() })
        }
    );
    let router = unary!(core, service, router, "Send", pb::SendRequest, |s, req| "send", logged("session_id", &req.session_id), {
        let attachments = req.attachments.into_iter();
        let message = Message {
            session_id: req.session_id,
            text: req.text,
            attachments: attachments.map(|a| Attachment { name: a.name, media_type: a.media_type, data: a.data.into() }).collect(),
        };
        s.send_command(&req.command_id, message).await?;
        Ok(pb::SendResponse::default())
    });
    let router =
        unary!(core, service, router, "Interrupt", pb::InterruptRequest, |s, req| "interrupt", logged("session_id", &req.session_id), {
            let done = s.interrupt_command(&req.command_id, &req.session_id).await?;
            Ok(pb::InterruptResponse { status: status(done).into(), ..Default::default() })
        });
    let router =
        unary!(core, service, router, "CloseSession", pb::CloseSessionRequest, |s, req| "close", logged("session_id", &req.session_id), {
            let done = s.close_command(&req.command_id, &req.session_id).await?;
            Ok(pb::CloseSessionResponse { status: status(done).into(), ..Default::default() })
        });
    let router = unary!(core, service, router, "ListSessions", pb::ListSessionsRequest, |s, _req| "list", String::new(), {
        let (views, sequence) = s.list().await?;
        let sessions = views.iter().map(session).collect();
        Ok(pb::ListSessionsResponse { sessions, sequence: u64::try_from(sequence).unwrap_or_default(), ..Default::default() })
    });
    let router = composer::routes(router, core, service)?;
    let approvals = Arc::clone(&core.approvals) as Arc<dyn tree::PendingRequests>;
    let router = tree::routes(router, core, service, approvals)?;
    let router = rpc_controls::routes(router, core, service)?;
    let mut router = rpc_listing::routes(router, core, service)?;
    for method in ["StartSession", "ResumeSession", "Interrupt", "CloseSession", "ListSessions"] {
        router = router.with_message_limit(SERVICE, method, REQUEST_MAX_BYTES)?;
    }
    router.with_message_limit(SERVICE, "Send", INPUT_MAX_BYTES)
}

pub(super) use unary;
