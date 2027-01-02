//! `fugue.uiactions.v1.UiActionsService`: the app watches for the requests of a workspace, says no
//! to a draft and reads what the user is asked to start. All are for the app client alone, asked
//! before the request is used.

use std::collections::BTreeMap;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::uiactions::v1 as pb;
use fugue_rpc::{BoxEventStream, CallContext, RpcResult, RpcRouter};
use fugue_uiactions::{Target, UiEvent};
use fugue_vault::{State, Vault};
use futures::stream;

use super::{wire, UiHost};
use crate::errors::rpc_error;
use crate::services::Core;
use crate::state::{ClientKind, HostState};

const SERVICE: &str = "fugue.uiactions.v1.UiActionsService";
/// A target is 2 KiB, which JSON may write six times over.
const MUTE_MAX_BYTES: usize = 16 << 10;
/// One event: a draft of 72 KiB, which JSON may write six times over, with its fields.
const SEND_MAX_BYTES: usize = 1 << 20;
/// A request id.
const GET_MAX_BYTES: usize = 4 << 10;

fn app_only(state: &HostState, ctx: CallContext) -> RpcResult<()> {
    let conn = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    match state.require_leased(conn)? {
        ClientKind::App => Ok(()),
        _ => Err(rpc_error(&Error::new(Code::PermissionDenied, "only the app client may use the screen requests"))),
    }
}

/// The events of one window until it goes away or the host drains.
fn watch(state: &HostState, ui: &UiHost, ctx: CallContext, req: pb::WatchRequest) -> RpcResult<BoxEventStream<pb::WatchResponse>> {
    app_only(state, ctx)?;
    if req.workspace_id.is_empty() {
        return Err(rpc_error(&Error::new(Code::InvalidArgument, "the workspace to watch is missing")));
    }
    let watch = ui.watchers.watch(req.workspace_id, req.screens.into_iter().collect());
    let ended = state.stream_end_rx();
    Ok(Box::pin(stream::unfold((watch, ended), |(watch, mut ended)| async move {
        let event = tokio::select! {
            biased;
            _ = ended.wait_for(|draining| *draining) => return None,
            event = watch.next() => event,
        };
        Some((Ok(event), (watch, ended)))
    })))
}

async fn mute(state: &HostState, ui: &UiHost, ctx: CallContext, req: pb::MuteUISessionRequest) -> RpcResult<pb::MuteUISessionResponse> {
    app_only(state, ctx)?;
    let target: BTreeMap<String, String> = req.target.into_iter().collect();
    ui.service.mute(&req.session_id, &req.screen, Target::from(target)).await.map_err(|error| rpc_error(&error))?;
    Ok(pb::MuteUISessionResponse::default())
}

/// What a window gets for a waiting request that `read` finds, stamped with the present state of the
/// vault; `None` while the vault is not open.
pub(super) fn stamped(vault: &Vault, read: impl FnOnce() -> Option<UiEvent>) -> Option<pb::UiEvent> {
    // Before the request is read: a lock between the two leaves the answer with a state that has
    // passed.
    let now = vault.snapshot();
    // A lock moves the state before it clears the requests: one drafted under the old state must not
    // be answered with the stamp of the new one.
    if now.state != State::Unlocked {
        return None;
    }
    read().map(|event| wire::message(event, &now))
}

/// A request that no longer waits, or one of before this start of the host, is not there.
fn get(state: &HostState, ui: &UiHost, vault: &Vault, ctx: CallContext, req: pb::GetRequestRequest) -> RpcResult<pb::GetRequestResponse> {
    app_only(state, ctx)?;
    let missing = || rpc_error(&Error::new(Code::NotFound, "no request waits under this id"));
    let mut response = pb::GetRequestResponse::default();
    *response.event.get_or_insert_default() = stamped(vault, || ui.service.asked(&req.request_id)).ok_or_else(missing)?;
    Ok(response)
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>, ui: &Arc<UiHost>) -> RpcResult<RpcRouter> {
    let (watch_state, watched) = (Arc::clone(&core.state), Arc::clone(ui));
    let (mute_state, muted) = (Arc::clone(&core.state), Arc::clone(ui));
    let (get_state, got, vault) = (Arc::clone(&core.state), Arc::clone(ui), core.vault.clone());
    router
        .route_server_stream(SERVICE, "Watch", SEND_MAX_BYTES, move |ctx, req: pb::WatchRequest| {
            let (state, ui) = (Arc::clone(&watch_state), Arc::clone(&watched));
            async move { watch(&state, &ui, ctx, req) }
        })
        .route_unary(SERVICE, "MuteUISession", move |ctx, req: pb::MuteUISessionRequest| {
            let (state, ui) = (Arc::clone(&mute_state), Arc::clone(&muted));
            async move { mute(&state, &ui, ctx, req).await }
        })
        .with_message_limit(SERVICE, "MuteUISession", MUTE_MAX_BYTES)?
        .route_unary(SERVICE, "GetRequest", move |ctx, req: pb::GetRequestRequest| {
            let (state, ui, vault) = (Arc::clone(&get_state), Arc::clone(&got), vault.clone());
            async move { get(&state, &ui, &vault, ctx, req) }
        })
        .with_message_limit(SERVICE, "GetRequest", GET_MAX_BYTES)
}
