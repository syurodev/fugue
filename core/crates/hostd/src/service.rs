//! Implementation of `fugue.host.v1.HostService` over `fugue_rpc::RpcRouter`.

use std::sync::Arc;

use fugue_proto::generated::fugue::host::v1::{
    subscribe_response, AcquireHeavySlotRequest, AcquireHeavySlotResponse, ClientCounts as ProtoClientCounts, ClientKind as ProtoKind,
    ErrorDetail as ProtoErrorDetail, HelloRequest, HelloResponse, HostStatusRequest, HostStatusResponse, ShutdownRequest, ShutdownResponse,
    SnapshotEvent, StreamEnd, SubscribeRequest, SubscribeResponse,
};
use fugue_proto::{hello_client_kind, set_status_clients, set_status_started_at};
use fugue_rpc::{encode_message, BoxEventStream, CallContext, ErrorCode, RpcError, RpcResult, RpcRouter};
use futures::stream;

use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::state::{ClientKind, HostState};

/// Fully-qualified protobuf service name for `HostService`.
pub const HOST_SERVICE_NAME: &str = "fugue.host.v1.HostService";
const ERROR_DETAIL_TYPE_NAME: &str = "fugue.host.v1.ErrorDetail";
const MAX_API_VERSIONS: usize = 64;
const MAX_TOPIC_BYTES: usize = 128;
const MAX_COMMAND_ID_BYTES: usize = 128;
/// One `Subscribe` frame (host-api §6.1 HA-07).
const SUBSCRIBE_SEND_MAX_BYTES: usize = 4 << 20;
/// Every request is a few short fields, and `Hello` is read before any lease.
const REQUEST_MAX_BYTES: usize = 64 * 1024;
/// A heavy-slot grant is one flag.
const HEAVY_SLOT_SEND_MAX_BYTES: usize = 1024;

fn validate_bounded_ident(field: &str, value: &str, max_bytes: usize) -> RpcResult<()> {
    if value.trim().is_empty() {
        return Err(RpcError::new(ErrorCode::InvalidArgument, format!("{field} is required")));
    }
    if value.len() > max_bytes {
        return Err(RpcError::new(ErrorCode::InvalidArgument, format!("{field} exceeds maximum length")));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(RpcError::new(ErrorCode::InvalidArgument, format!("{field} must not contain control characters")));
    }
    Ok(())
}

/// Builds the `fugue_rpc::RpcRouter` serving all `HostService` RPCs.
pub fn build_host_router(state: Arc<HostState>, logger: Arc<HostLogger>) -> RpcRouter {
    let s_hello = Arc::clone(&state);
    let l_hello = Arc::clone(&logger);
    let s_status = Arc::clone(&state);
    let s_shutdown = Arc::clone(&state);
    let l_shutdown = Arc::clone(&logger);
    let s_sub = Arc::clone(&state);
    let s_heavy = Arc::clone(&state);

    RpcRouter::new()
        .with_default_message_limit(REQUEST_MAX_BYTES)
        .route_unary(HOST_SERVICE_NAME, "Hello", move |ctx, req: HelloRequest| {
            let state = Arc::clone(&s_hello);
            let logger = Arc::clone(&l_hello);
            async move { handle_hello(&state, &logger, ctx, req) }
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
            async move { handle_subscribe(&state, ctx, req) }
        })
        .route_server_stream(HOST_SERVICE_NAME, "AcquireHeavySlot", HEAVY_SLOT_SEND_MAX_BYTES, move |ctx, _req: AcquireHeavySlotRequest| {
            let state = Arc::clone(&s_heavy);
            async move { handle_acquire_heavy_slot(&state, ctx).await }
        })
}

fn require_conn_id(ctx: CallContext) -> RpcResult<fugue_rpc::ConnectionId> {
    ctx.conn_id().ok_or_else(|| RpcError::new(ErrorCode::Internal, "the connection state is missing"))
}

fn map_client_kind(req: &HelloRequest) -> RpcResult<ClientKind> {
    match hello_client_kind(req) {
        Some(ProtoKind::CLIENT_KIND_TUI) => Ok(ClientKind::Tui),
        Some(ProtoKind::CLIENT_KIND_CLI) => Ok(ClientKind::Cli),
        Some(ProtoKind::CLIENT_KIND_APP) => Ok(ClientKind::App),
        Some(ProtoKind::CLIENT_KIND_APP_BACKGROUND) => Ok(ClientKind::AppBackground),
        _ => Err(RpcError::new(ErrorCode::InvalidArgument, "client_kind is missing or unknown")),
    }
}

fn unsupported_version_error(state: &HostState) -> RpcError {
    let detail = ProtoErrorDetail {
        code: "unsupported_version".to_string(),
        supported_api_versions: state.supported_api_versions.clone(),
        ..Default::default()
    };
    let wire = encode_message(&detail);
    RpcError::new(ErrorCode::FailedPrecondition, "unsupported Host API version").with_proto_detail(ERROR_DETAIL_TYPE_NAME, &wire)
}

fn handle_hello(state: &HostState, logger: &HostLogger, ctx: CallContext, req: HelloRequest) -> RpcResult<HelloResponse> {
    if req.supported_api_versions.len() > MAX_API_VERSIONS {
        return Err(RpcError::new(ErrorCode::InvalidArgument, "supported_api_versions exceeds maximum length"));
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
    state.lease_hello(conn_id, kind)?;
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
    state.trigger_shutdown(req.force);
    Ok(ShutdownResponse::default())
}

fn handle_subscribe(state: &HostState, ctx: CallContext, req: SubscribeRequest) -> RpcResult<BoxEventStream<SubscribeResponse>> {
    let conn_id = require_conn_id(ctx)?;
    state.require_leased(conn_id)?;
    validate_bounded_ident("topic", &req.topic, MAX_TOPIC_BYTES)?;
    let snapshot = SubscribeResponse {
        kind: Some(subscribe_response::Kind::Snapshot(Box::new(SnapshotEvent {
            sequence: 0,
            state: Vec::new(),
            incarnation_id: state.incarnation_id.clone(),
            ..Default::default()
        }))),
        ..Default::default()
    };
    let end_rx = state.stream_end_rx();
    let s = stream::unfold((0u8, Some(snapshot), end_rx), |(phase, pending, mut rx)| async move {
        match phase {
            0 => pending.map(|snap| (Ok(snap), (1, None, rx))),
            1 => {
                if !*rx.borrow() {
                    let _ = rx.changed().await;
                }
                let end = SubscribeResponse {
                    kind: Some(subscribe_response::Kind::End(Box::new(StreamEnd { resync_required: false, ..Default::default() }))),
                    ..Default::default()
                };
                Some((Ok(end), (2, None, rx)))
            }
            _ => None,
        }
    });
    Ok(Box::pin(s))
}

async fn handle_acquire_heavy_slot(state: &HostState, ctx: CallContext) -> RpcResult<BoxEventStream<AcquireHeavySlotResponse>> {
    let conn_id = require_conn_id(ctx)?;
    state.require_leased(conn_id)?;
    let Some(permit) = state.acquire_heavy_slot().await else {
        return Err(RpcError::new(ErrorCode::Unavailable, "host is shutting down"));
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
mod tests {
    use super::*;
    use fugue_rpc::{ConnectionId, ShutdownHandle};

    fn test_state() -> (Arc<HostState>, Arc<HostLogger>, std::path::PathBuf) {
        static SVC_TEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SVC_TEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fugue-hostd-svc-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (handle, _rx) = ShutdownHandle::new();
        let state = HostState::new(handle);
        let uid = fugue_rpc::current_euid().unwrap();
        let logger = Arc::new(HostLogger::open(&dir, uid, LogLevel::Info).unwrap());
        (state, logger, dir)
    }

    #[test]
    fn hello_rejects_oversized_api_version_list() {
        let (state, logger, dir) = test_state();
        let ctx = CallContext::new(Some(ConnectionId(3)), None);
        let req = HelloRequest {
            supported_api_versions: vec!["v1".to_string(); MAX_API_VERSIONS + 1],
            client_kind: ProtoKind::CLIENT_KIND_CLI.into(),
            ..Default::default()
        };
        let err = handle_hello(&state, &logger, ctx, req).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_oversized_or_control_char_command_id_and_topic() {
        let (state, logger, dir) = test_state();
        let ctx = CallContext::new(Some(ConnectionId(4)), None);
        state.open_conn(ConnectionId(4));
        let hello = HelloRequest {
            supported_api_versions: vec!["v1".to_string()],
            client_kind: ProtoKind::CLIENT_KIND_CLI.into(),
            ..Default::default()
        };
        handle_hello(&state, &logger, ctx, hello).unwrap();

        let bad_cmd = ShutdownRequest { command_id: "a".repeat(MAX_COMMAND_ID_BYTES + 1), ..Default::default() };
        assert_eq!(handle_shutdown(&state, &logger, ctx, bad_cmd).unwrap_err().code(), ErrorCode::InvalidArgument);
        let ctrl_cmd = ShutdownRequest { command_id: "cmd\n1".to_string(), ..Default::default() };
        assert_eq!(handle_shutdown(&state, &logger, ctx, ctrl_cmd).unwrap_err().code(), ErrorCode::InvalidArgument);

        let bad_topic = SubscribeRequest { topic: "t".repeat(MAX_TOPIC_BYTES + 1), ..Default::default() };
        assert_eq!(handle_subscribe(&state, ctx, bad_topic).err().unwrap().code(), ErrorCode::InvalidArgument);
        let ctrl_topic = SubscribeRequest { topic: "topic\0bad".to_string(), ..Default::default() };
        assert_eq!(handle_subscribe(&state, ctx, ctrl_topic).err().unwrap().code(), ErrorCode::InvalidArgument);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hello_rejects_unsupported_version_with_proto_detail() {
        let (state, logger, dir) = test_state();
        let ctx = CallContext::new(Some(ConnectionId(1)), None);
        state.open_conn(ConnectionId(1));
        let req = HelloRequest {
            supported_api_versions: vec!["v9".to_string()],
            client_kind: ProtoKind::CLIENT_KIND_CLI.into(),
            ..Default::default()
        };
        let err = handle_hello(&state, &logger, ctx, req).unwrap_err();
        assert_eq!(err.code(), ErrorCode::FailedPrecondition);
        let pd = err.proto_detail().unwrap();
        assert_eq!(pd.type_url, ERROR_DETAIL_TYPE_NAME);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shutdown_requires_command_id() {
        let (state, logger, dir) = test_state();
        let ctx = CallContext::new(Some(ConnectionId(2)), None);
        state.open_conn(ConnectionId(2));
        let hello = HelloRequest {
            supported_api_versions: vec!["v1".to_string()],
            client_kind: ProtoKind::CLIENT_KIND_CLI.into(),
            ..Default::default()
        };
        handle_hello(&state, &logger, ctx, hello).unwrap();
        let err = handle_shutdown(&state, &logger, ctx, ShutdownRequest::default()).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
