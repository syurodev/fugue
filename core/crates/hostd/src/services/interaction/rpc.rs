//! `fugue.interaction.v1.InteractionService`. Only the desktop app lists and answers: a CLI, the
//! app's background process and anything of a vendor's tree (refused at `Hello`) may not.

use std::sync::Arc;

use fugue_interaction::{MAX_ANSWER_BYTES, MAX_SECRET_ANSWER_BYTES};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::interaction::v1 as pb;
use fugue_rpc::{CallContext, RpcResult, RpcRouter};

use super::answer::{Given, Reply};
use super::{card, Approvals, TOPIC};
use crate::errors::rpc_error;
use crate::services::Core;
use crate::state::{ClientKind, HostState};

const SERVICE: &str = "fugue.interaction.v1.InteractionService";
/// One `Answer`: a secret value beside the plain answers of the other questions, as the Go host
/// bounds it.
const ANSWER_REQUEST_MAX_BYTES: usize = MAX_SECRET_ANSWER_BYTES + 4 * MAX_ANSWER_BYTES;

/// The caller's name for the log, when it is the desktop app.
fn app(state: &HostState, ctx: CallContext) -> RpcResult<String> {
    let conn = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    if state.require_leased(conn)? != ClientKind::App {
        return Err(rpc_error(&Error::new(Code::PermissionDenied, "only the desktop app may list and answer interaction requests")));
    }
    let pid = ctx.peer_cred().and_then(|peer| peer.pid).unwrap_or_default();
    Ok(format!("app/{}/pid-{pid}", conn.0))
}

async fn list(approvals: &Approvals) -> RpcResult<pb::ListPendingResponse> {
    // The sequence before the requests: one published in between is in the list, in the stream
    // after the sequence, or in both, and applying it twice is harmless.
    let sequence = approvals.hub.sequence(TOPIC);
    let tickets = approvals.owner.pending();
    let requests = tokio::task::spawn_blocking(move || card::pending_requests(&tickets))
        .await
        .map_err(|err| rpc_error(&Error::wrap(Code::Internal, "build the approval cards", err)))?;
    Ok(pb::ListPendingResponse { requests, sequence, ..Default::default() })
}

/// Every secret value is wrapped first, so that it is wiped whatever refuses the call. The
/// request is never formatted: `secret_value` has no `debug_redact` in the contract.
fn reply(request: pb::AnswerRequest) -> Reply {
    let answers = request
        .answers
        .into_iter()
        .map(|answer| Given {
            question_id: answer.question_id,
            option_ids: answer.option_ids,
            text: answer.text,
            secret_id: answer.secret_id,
            value: Some(answer.secret_value).filter(|value| !value.is_empty()).map(Secret::new),
            save_name: answer.save_secret_name,
            save_kind: answer.save_scope_kind,
            save_scope: answer.save_scope_id,
        })
        .collect();
    Reply {
        command_id: request.command_id,
        incarnation: request.incarnation,
        request_id: request.request_id,
        outcome: request.outcome,
        option_id: request.option_id.unwrap_or_default(),
        text: request.text.unwrap_or_default(),
        answers,
        client: String::new(),
    }
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>) -> RpcResult<RpcRouter> {
    let (list_state, listed) = (Arc::clone(&core.state), Arc::clone(&core.approvals));
    let (answer_state, answered) = (Arc::clone(&core.state), Arc::clone(&core.approvals));
    router
        .route_unary(SERVICE, "ListPending", move |ctx, _req: pb::ListPendingRequest| {
            let (state, approvals) = (Arc::clone(&list_state), Arc::clone(&listed));
            async move {
                app(&state, ctx)?;
                list(&approvals).await
            }
        })
        .route_unary(SERVICE, "Answer", move |ctx, req: pb::AnswerRequest| {
            let (state, approvals) = (Arc::clone(&answer_state), Arc::clone(&answered));
            async move {
                let mut reply = reply(req);
                reply.client = app(&state, ctx)?;
                let (request_id, outcome) = (reply.request_id.clone(), reply.outcome.clone());
                approvals.answer(reply).await.map_err(|err| rpc_error(&err))?;
                Ok(pb::AnswerResponse { request_id, outcome, ..Default::default() })
            }
        })
        .with_message_limit(SERVICE, "Answer", ANSWER_REQUEST_MAX_BYTES)
}
