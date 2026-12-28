use super::*;
use fugue_rpc::{ConnectionId, ErrorCode, ShutdownHandle};

fn test_state() -> (Arc<HostState>, Arc<HostLogger>, std::path::PathBuf) {
    static SVC_TEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SVC_TEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("fugue-hostd-svc-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (handle, _rx) = ShutdownHandle::new();
    let state = HostState::for_test(handle);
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
fn rejects_oversized_or_control_char_command_id() {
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
    assert_eq!(pd.type_url, "fugue.host.v1.ErrorDetail");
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

#[test]
fn a_hello_the_drain_refuses_leaves_the_connection_as_it_was() {
    let (state, logger, dir) = test_state();
    let ctx = CallContext::new(Some(ConnectionId(7)), None);
    state.open_conn(ConnectionId(7));
    state.trigger_shutdown(false, "idle_grace");

    for _ in 0..2 {
        let hello = HelloRequest {
            supported_api_versions: vec!["v1".to_string()],
            client_kind: ProtoKind::CLIENT_KIND_APP.into(),
            ..Default::default()
        };
        let refused = handle_hello(&state, &logger, ctx, hello).unwrap_err();
        assert_eq!(refused.code(), ErrorCode::Unavailable, "{refused:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each refusal of a shutdown says why, and the host goes on serving.
#[test]
fn a_refused_shutdown_drains_nothing() {
    let (state, logger, dir) = test_state();
    let ctx = CallContext::new(Some(ConnectionId(8)), None);
    state.open_conn(ConnectionId(8));
    let hello = HelloRequest {
        supported_api_versions: vec!["v1".to_string()],
        client_kind: ProtoKind::CLIENT_KIND_CLI.into(),
        ..Default::default()
    };
    handle_hello(&state, &logger, ctx, hello).unwrap();
    for (command_id, message) in [
        (String::new(), "command_id is required"),
        ("  ".to_string(), "command_id is required"),
        ("a".repeat(MAX_COMMAND_ID_BYTES + 1), "command_id exceeds maximum length"),
        ("cmd\n1".to_string(), "command_id must not contain control characters"),
    ] {
        let refused = handle_shutdown(&state, &logger, ctx, ShutdownRequest { command_id, ..Default::default() }).unwrap_err();
        assert_eq!((crate::errors::reason(&refused).as_str(), refused.message()), ("invalid_argument", message));
        assert!(!state.is_draining(), "{message}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
