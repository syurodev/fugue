//! `fugue.host.v1.HostService`.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::host::v1::{
    subscribe_response, AcquireHeavySlotRequest, AcquireHeavySlotResponse, ClientCounts as ProtoClientCounts, ClientKind as ProtoKind,
    ErrorDetail as ProtoErrorDetail, HelloRequest, HelloResponse, HostEvent, HostStatusRequest, HostStatusResponse, ShutdownRequest,
    ShutdownResponse, SnapshotEvent, StreamEnd, SubscribeRequest, SubscribeResponse,
};
use fugue_proto::{hello_client_kind, set_status_clients, set_status_started_at};
use fugue_rpc::{BoxEventStream, CallContext, RpcResult, RpcRouter};
use futures::stream;

use super::vendor::VendorSessions;
use super::Core;
use crate::config::LogLevel;
use crate::errors::{refusal, rpc_error};
use crate::events::{Cursor, EventHub, Subscription};
use crate::log::HostLogger;
use crate::state::{ClientKind, HostState};

/// Fully-qualified protobuf service name for `HostService`.
const HOST_SERVICE_NAME: &str = "fugue.host.v1.HostService";
const MAX_API_VERSIONS: usize = 64;
const MAX_COMMAND_ID_BYTES: usize = 128;
/// One `Subscribe` frame (host-api §6.1 HA-07).
const SUBSCRIBE_SEND_MAX_BYTES: usize = 4 << 20;
/// A heavy-slot grant is one flag.
const HEAVY_SLOT_SEND_MAX_BYTES: usize = 1024;

fn invalid(message: impl Into<String>) -> fugue_rpc::RpcError {
    rpc_error(&Error::new(Code::InvalidArgument, message))
}

fn validate_bounded_ident(field: &str, value: &str, max_bytes: usize) -> RpcResult<()> {
    if value.trim().is_empty() {
        return Err(invalid(format!("{field} is required")));
    }
    if value.len() > max_bytes {
        return Err(invalid(format!("{field} exceeds maximum length")));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(invalid(format!("{field} must not contain control characters")));
    }
    Ok(())
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>) -> RpcRouter {
    let (state, logger, hub) = (&core.state, &core.logger, &core.hub);
    let s_hello = Arc::clone(state);
    let l_hello = Arc::clone(logger);
    let s_status = Arc::clone(state);
    let s_shutdown = Arc::clone(state);
    let l_shutdown = Arc::clone(logger);
    let s_sub = Arc::clone(state);
    let h_sub = Arc::clone(hub);
    let s_heavy = Arc::clone(state);
    let v_hello = Arc::clone(&core.vendors);

    router
        .route_unary(HOST_SERVICE_NAME, "Hello", move |ctx, req: HelloRequest| {
            let state = Arc::clone(&s_hello);
            let logger = Arc::clone(&l_hello);
            let vendors = Arc::clone(&v_hello);
            async move {
                refuse_vendor_peer(&vendors, ctx).await?;
                handle_hello(&state, &logger, ctx, req)
            }
        })
        .route_unary(HOST_SERVICE_NAME, "HostStatus", move |ctx, _req: HostStatusRequest| {
            let state = Arc::clone(&s_status);
            async move { handle_host_status(&state, ctx) }
        })
        .route_unary(HOST_SERVICE_NAME, "Shutdown", move |ctx, req: ShutdownRequest| {
            let state = Arc::clone(&s_shutdown);
            let logger = Arc::clone(&l_shutdown);
            async move { handle_shutdown(&state, &logger, ctx, req) }
        })
        .route_server_stream(HOST_SERVICE_NAME, "Subscribe", SUBSCRIBE_SEND_MAX_BYTES, move |ctx, req: SubscribeRequest| {
            let state = Arc::clone(&s_sub);
            let hub = Arc::clone(&h_sub);
            async move { handle_subscribe(&state, &hub, ctx, req).await }
        })
        .route_server_stream(HOST_SERVICE_NAME, "AcquireHeavySlot", HEAVY_SLOT_SEND_MAX_BYTES, move |ctx, _req: AcquireHeavySlotRequest| {
            let state = Arc::clone(&s_heavy);
            async move { handle_acquire_heavy_slot(&state, ctx).await }
        })
}

/// A process of a vendor's own tree never becomes a local client: it could answer its own
/// requests or reach the vault. An unknown process id or an unreadable tree is a refusal.
async fn refuse_vendor_peer(vendors: &VendorSessions, ctx: CallContext) -> RpcResult<()> {
    let denied = || rpc_error(&Error::new(Code::PermissionDenied, "this process may not act as a local client"));
    let pid = ctx.peer_cred().and_then(|peer| peer.pid).filter(|pid| *pid > 0).ok_or_else(denied)?;
    match vendors.owns_peer(pid).await {
        Ok(false) => Ok(()),
        _ => Err(denied()),
    }
}

fn require_conn_id(ctx: CallContext) -> RpcResult<fugue_rpc::ConnectionId> {
    ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))
}

fn map_client_kind(req: &HelloRequest) -> RpcResult<ClientKind> {
    match hello_client_kind(req) {
        Some(ProtoKind::CLIENT_KIND_TUI) => Ok(ClientKind::Tui),
        Some(ProtoKind::CLIENT_KIND_CLI) => Ok(ClientKind::Cli),
        Some(ProtoKind::CLIENT_KIND_APP) => Ok(ClientKind::App),
        Some(ProtoKind::CLIENT_KIND_APP_BACKGROUND) => Ok(ClientKind::AppBackground),
        _ => Err(invalid("client_kind is missing or unknown")),
    }
}

fn unsupported_version_error(state: &HostState) -> fugue_rpc::RpcError {
    let detail = ProtoErrorDetail { supported_api_versions: state.supported_api_versions.clone(), ..Default::default() };
    refusal(&Error::new(Code::UnsupportedVersion, "unsupported Host API version"), detail)
}

fn handle_hello(state: &HostState, logger: &HostLogger, ctx: CallContext, req: HelloRequest) -> RpcResult<HelloResponse> {
    if req.supported_api_versions.len() > MAX_API_VERSIONS {
        return Err(invalid("supported_api_versions exceeds maximum length"));
    }
    let conn_id = require_conn_id(ctx)?;
    state.begin_hello(conn_id)?;
    let kind = match map_client_kind(&req) {
        Ok(k) => k,
        Err(err) => {
            state.fail_hello(conn_id);
            return Err(err);
        }
    };
    let Some(api_version) = state.negotiate_version(&req.supported_api_versions) else {
        state.fail_hello(conn_id);
        return Err(unsupported_version_error(state));
    };
    if let Err(err) = state.lease_hello(conn_id, kind) {
        state.fail_hello(conn_id);
        return Err(err);
    }
    logger.log(LogLevel::Info, "client hello accepted");
    Ok(HelloResponse { api_version, host_version: state.host_version.clone(), ..Default::default() })
}

fn handle_host_status(state: &HostState, ctx: CallContext) -> RpcResult<HostStatusResponse> {
    let conn_id = require_conn_id(ctx)?;
    state.require_leased(conn_id)?;
    let counts = state.client_counts();
    let mut resp = HostStatusResponse {
        host_version: state.host_version.clone(),
        supported_api_versions: state.supported_api_versions.clone(),
        incarnation_id: state.incarnation_id.clone(),
        ..Default::default()
    };
    set_status_started_at(&mut resp, state.started_at_secs, state.started_at_nanos);
    set_status_clients(
        &mut resp,
        ProtoClientCounts {
            tui: counts.tui,
            cli: counts.cli,
            app: counts.app,
            app_background: counts.app_background,
            total: counts.total,
            ..Default::default()
        },
    );
    Ok(resp)
}

fn handle_shutdown(state: &HostState, logger: &HostLogger, ctx: CallContext, req: ShutdownRequest) -> RpcResult<ShutdownResponse> {
    let conn_id = require_conn_id(ctx)?;
    state.require_leased(conn_id)?;
    validate_bounded_ident("command_id", &req.command_id, MAX_COMMAND_ID_BYTES)?;
    logger.log(LogLevel::Info, if req.force { "shutdown requested (force)" } else { "shutdown requested (graceful)" });
    state.trigger_shutdown(req.force, "shutdown");
    Ok(ShutdownResponse::default())
}

/// The next message of a subscription: the snapshot, the events, then the end.
async fn next_message(
    mut live: Option<Box<(Subscription, Arc<EventHub>)>>,
) -> Option<(RpcResult<SubscribeResponse>, Option<Box<(Subscription, Arc<EventHub>)>>)> {
    let (subscription, hub) = live.as_deref_mut()?;
    let kind = if let Some((state, sequence)) = subscription.take_snapshot() {
        let incarnation_id = hub.incarnation().to_string();
        subscribe_response::Kind::Snapshot(Box::new(SnapshotEvent { sequence, state, incarnation_id, ..Default::default() }))
    } else if let Some(event) = subscription.next().await {
        subscribe_response::Kind::Event(Box::new(HostEvent {
            sequence: event.seq,
            r#type: event.kind.to_string(),
            payload: event.payload.to_vec(),
            ..Default::default()
        }))
    } else {
        let resync_required = subscription.resync_required();
        live = None;
        subscribe_response::Kind::End(Box::new(StreamEnd { resync_required, ..Default::default() }))
    };
    Some((Ok(SubscribeResponse { kind: Some(kind), ..Default::default() }), live))
}

async fn handle_subscribe(
    state: &HostState,
    hub: &Arc<EventHub>,
    ctx: CallContext,
    req: SubscribeRequest,
) -> RpcResult<BoxEventStream<SubscribeResponse>> {
    let conn_id = require_conn_id(ctx)?;
    if state.require_leased(conn_id)? != ClientKind::App && hub.is_app_only(&req.topic) {
        return Err(rpc_error(&Error::new(Code::PermissionDenied, "the topic is not available to this principal")));
    }
    let cursor = req.cursor.as_option().map(|c| Cursor { topic: &c.topic, incarnation: &c.incarnation_id, sequence: c.sequence });
    let subscription = hub.subscribe(&req.topic, cursor).await.map_err(|err| rpc_error(&err))?;
    let live = Box::new((subscription, Arc::clone(hub)));
    Ok(Box::pin(stream::unfold(Some(live), next_message)))
}

async fn handle_acquire_heavy_slot(state: &HostState, ctx: CallContext) -> RpcResult<BoxEventStream<AcquireHeavySlotResponse>> {
    let conn_id = require_conn_id(ctx)?;
    state.require_leased(conn_id)?;
    let Some(permit) = state.acquire_heavy_slot().await else {
        return Err(rpc_error(&Error::new(Code::Unavailable, "host is shutting down")));
    };
    let end_rx = state.stream_end_rx();
    let s = stream::unfold((0u8, Some(permit), end_rx), |(phase, permit, mut rx)| async move {
        match phase {
            0 => {
                let msg = AcquireHeavySlotResponse { acquired: true, ..Default::default() };
                Some((Ok(msg), (1, permit, rx)))
            }
            1 => {
                if !*rx.borrow() {
                    let _ = rx.changed().await;
                }
                drop(permit);
                None
            }
            _ => None,
        }
    });
    Ok(Box::pin(s))
}

#[cfg(test)]
#[path = "../tests/host.rs"]
mod tests;
