//! The session principal over the runtime: what a start hands out, who may attach with it and
//! when it ends. The handlers are called as the server calls them, with a peer of the test's.

use std::fs;
use std::path::Path;

use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{CallContext, ConnectionId, ErrorCode, PeerCred, RpcResult, ShutdownHandle};
use fugue_vendor_contract::StartSpec;

use super::*;
use crate::services::sessiontools::{self, SessionTools};
use crate::state::HostState;

pub(super) const PID: i32 = 4242;
pub(super) const OTHER_PID: i32 = 4343;

/// The service over a host, with connections of its own.
pub(super) struct Served {
    pub(super) state: Arc<HostState>,
    pub(super) tools: Arc<SessionTools>,
    pub(super) approvals: Arc<Approvals>,
}

impl Served {
    pub(super) fn over(host: &Host) -> Self {
        let state = HostState::for_test(ShutdownHandle::new().0);
        let approvals = host.approvals.clone().unwrap_or_else(|| {
            let logger = HostLogger::open(&host.data.dir.join("data"), fugue_rpc::current_euid().unwrap(), LogLevel::Info);
            let ids = Arc::new(Sequence::new("read"));
            let secrets = SecretStore::new(Arc::clone(&host.data.store), host.data.vault.clone(), Arc::new(SystemClock), ids);
            approvals::open(&host.data, &host.hub, &Arc::new(logger.unwrap()), Arc::new(Protected::new(secrets)))
        });
        Self::with(host, state, approvals)
    }

    /// Over approvals of the test's own.
    pub(super) fn with(host: &Host, state: Arc<HostState>, approvals: Arc<Approvals>) -> Self {
        Self::remembering(host, state, approvals, session_fakes::memory_of(&host.data))
    }

    /// And over a memory of the test's own.
    pub(super) fn remembering(host: &Host, state: Arc<HostState>, approvals: Arc<Approvals>, memory: fugue_memory::Memory) -> Self {
        let ports = sessiontools::Ports {
            state: Arc::clone(&state),
            vault: host.data.vault.clone(),
            vendors: Arc::clone(&host.service),
            transcripts: Arc::clone(&host.transcripts),
            approvals: Arc::clone(&approvals),
            memory,
            store: Arc::clone(&host.data.store),
            logger: Arc::clone(&host.logger),
        };
        Self { state, tools: Arc::new(SessionTools::new(ports)), approvals }
    }

    pub(super) fn connection(&self, conn: u64, pid: Option<i32>) -> CallContext {
        CallContext::new(Some(ConnectionId(conn)), Some(PeerCred::new(501, 20, pid)))
    }

    /// Attaches on a new connection `conn`.
    pub(super) async fn attach(&self, conn: u64, token: &Secret<String>, pid: Option<i32>) -> RpcResult<pb::AttachResponse> {
        self.state.open_conn(ConnectionId(conn));
        let request = pb::AttachRequest { session_token: token.reveal().clone(), ..Default::default() };
        self.tools.attach(self.connection(conn, pid), request).await
    }

    /// The code every call of the attached connection `conn` is refused with.
    async fn refusals(&self, conn: u64) -> [ErrorCode; 3] {
        let ctx = self.connection(conn, Some(PID));
        let call = pb::CallToolRequest { name: "fugue_memory_overview".to_owned(), ..Default::default() };
        [
            self.tools.list_tools(ctx).unwrap_err().code(),
            self.tools.call_tool(ctx, call).await.unwrap_err().code(),
            self.tools.instructions(ctx).await.unwrap_err().code(),
        ]
    }
}

pub(super) fn spec(host: &Host) -> StartSpec {
    host.vendor.specs.lock().unwrap().last().unwrap().clone()
}

pub(super) async fn started(host: &Host, command: &str, pid: i32) -> (String, Secret<String>) {
    *host.vendor.pid.lock().unwrap() = pid;
    let view = host.service.start_command(command, "claude", host.target()).await.unwrap();
    (view.session_id, spec(host).session_token)
}

pub(super) fn starting(host: &Host) -> tokio::task::JoinHandle<Result<view::View, failure::Failed>> {
    let (service, target) = (Arc::clone(&host.service), host.target());
    tokio::spawn(async move { service.start_command("start-1", "claude", target).await })
}

/// The first file under `dir` that holds `text`.
fn holding(dir: &Path, text: &str) -> Option<String> {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if let Some(found) = holding(&path, text) {
                return Some(found);
            }
        } else if fs::read(&path).is_ok_and(|bytes| bytes.windows(text.len()).any(|window| window == text.as_bytes())) {
            return Some(path.display().to_string());
        }
    }
    None
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_hands_the_bridge_a_token_that_reaches_no_argv_log_journal_or_file() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    let spec = spec(&host);
    assert_eq!(token.reveal().len(), 64);
    assert_eq!((spec.bridge_binary.as_str(), spec.bridge_socket.as_str()), ("/fugue/fugue-mcp-bridge", "/fugue/host.sock"));
    assert_eq!(spec.bridge_pre_approved, ["fugue_view_image"], "one tool is pre-approved, no memory tool");
    let argv = fugue_claude::session_argv(Path::new("claude"), &spec).unwrap();
    let argv: Vec<_> = argv.iter().map(|arg| arg.to_string_lossy()).collect();
    let argv = argv.join(" ");
    // By its exact name: the memory tools are asked for as before.
    assert!(argv.contains("--allowedTools mcp__fugue__fugue_view_image --mcp-config"), "{argv}");
    assert!(!argv.contains("fugue_memory"), "{argv}");
    assert!(argv.contains("${FUGUE_SESSION_TOKEN}") && !argv.contains(token.reveal()), "{}", argv.len());

    let served = Served::over(&host);
    served.attach(1, &token, Some(PID)).await.unwrap();
    let request = pb::AttachRequest { session_token: token.reveal().clone(), ..Default::default() };
    assert!(!format!("{request:?}").contains(token.reveal()), "the request prints the token");

    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    let journal = format!("{:?}", host.journal(&session).await);
    assert!(!journal.contains(token.reveal()), "the journal holds the token");
    assert_eq!(holding(&host.data.dir, token.reveal()), None, "a file holds the token");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_attached_session_gets_the_memory_tools_the_image_tool_and_no_other() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    let served = Served::over(&host);
    let attached = served.attach(1, &token, Some(PID)).await.unwrap();
    assert_eq!((attached.session_id, attached.role.as_str()), (session, "assistant"));
    let ctx = served.connection(1, Some(PID));
    let names: Vec<String> = served.tools.list_tools(ctx).unwrap().tools.into_iter().map(|tool| tool.name).collect();
    assert_eq!(names, ["fugue_memory_get", "fugue_memory_overview", "fugue_memory_search", "fugue_memory_write", "fugue_view_image"]);
    for name in ["fugue_db_query", "fugue_task_start", "Bash", ""] {
        let call = pb::CallToolRequest { name: name.to_owned(), ..Default::default() };
        let missing = served.tools.call_tool(ctx, call).await.unwrap_err();
        assert_eq!((missing.code(), missing.message()), (ErrorCode::NotFound, "the tool is not available to this session"), "{name}");
    }
    let instructions = served.tools.instructions(ctx).await.unwrap().instructions;
    assert!(instructions.starts_with(&fugue_memory::instructions_preamble()), "{instructions}");
    // A connection that attached nothing is served none of it.
    served.state.open_conn(ConnectionId(2));
    assert_eq!(served.refusals(2).await, [ErrorCode::PermissionDenied; 3]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_process_of_the_very_session_of_the_token_attaches() {
    let host = Host::start().await;
    let (_, first) = started(&host, "start-1", PID).await;
    // The fake's sessions share their output: the first one's is held, so that it stays running.
    let _first_output = host.vendor.output.lock().unwrap().take();
    let (_, second) = started(&host, "start-2", OTHER_PID).await;
    let served = Served::over(&host);
    let strangers = [Some(OTHER_PID), Some(999), Some(0), Some(-1), None];
    for (conn, pid) in (1..).zip(strangers) {
        let refused = served.attach(conn, &first, pid).await.unwrap_err();
        assert_eq!((refused.code(), refused.message()), (ErrorCode::PermissionDenied, "the session token is not valid"), "{pid:?}");
    }
    let wrong = Secret::new("0".repeat(64));
    let refused = served.attach(10, &wrong, Some(PID)).await.unwrap_err();
    assert_eq!(refused.message(), "the session token is not valid", "one set of words for both");
    served.attach(11, &first, Some(PID)).await.unwrap();
    served.attach(12, &second, Some(OTHER_PID)).await.unwrap();
    host.stop().await;
}

/// No process has the id 0 or less, whatever a tree would say of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_without_a_process_id_attaches_nothing() {
    let host = Host::start().await;
    let (_, token) = started(&host, "start-1", 0).await;
    let served = Served::over(&host);
    assert!(served.attach(1, &token, Some(0)).await.is_err());
    assert!(served.attach(2, &token, None).await.is_err());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_bridge_attaches_while_its_vendor_is_still_starting() {
    let host = Host::start().await;
    *host.vendor.pid.lock().unwrap() = PID;
    host.vendor.spawn_gate.hold();
    host.vendor.start_gate.hold();
    let start = starting(&host);
    host.vendor.spawn_gate.entered.notified().await;
    let token = spec(&host).session_token;
    let served = Served::over(&host);
    let mut attach = Box::pin(served.attach(1, &token, Some(PID)));
    assert!(futures::poll!(&mut attach).is_pending(), "the check must wait for the spawn to register");
    host.vendor.spawn_gate.release();
    attach.await.unwrap();
    assert!(served.attach(2, &token, Some(OTHER_PID)).await.is_err());
    host.vendor.start_gate.release();
    start.await.unwrap().unwrap();
    assert!(served.tools.list_tools(served.connection(1, Some(PID))).is_ok(), "the install ended the token");
    host.stop().await;
}

/// What can happen while a peer check waits for a spawn to register.
#[tokio::test(flavor = "multi_thread")]
async fn a_close_or_a_lock_while_the_peer_is_checked_refuses_the_attach() {
    for lock in [false, true] {
        let host = Host::start().await;
        *host.vendor.pid.lock().unwrap() = PID;
        host.vendor.spawn_gate.hold();
        let start = starting(&host);
        host.vendor.spawn_gate.entered.notified().await;
        let spec = spec(&host);
        let served = Served::over(&host);
        let mut attach = Box::pin(served.attach(1, &spec.session_token, Some(PID)));
        assert!(futures::poll!(&mut attach).is_pending());
        if lock {
            host.data.vault.lock();
        } else {
            host.service.tokens().revoke_session(&spec.session_id);
        }
        host.vendor.spawn_gate.release();
        let refused = attach.await.unwrap_err().code();
        assert_eq!(refused, if lock { ErrorCode::FailedPrecondition } else { ErrorCode::PermissionDenied });
        assert!(served.tools.list_tools(served.connection(1, Some(PID))).is_err());
        let _ = start.await.unwrap();
        host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_vault_refuses_every_call() {
    let host = Host::start().await;
    let (_, token) = started(&host, "start-1", PID).await;
    let served = Served::over(&host);
    served.attach(1, &token, Some(PID)).await.unwrap();
    host.data.vault.lock();
    assert_eq!(served.refusals(1).await, [ErrorCode::FailedPrecondition; 3]);
    assert_eq!(served.attach(2, &token, Some(PID)).await.unwrap_err().code(), ErrorCode::FailedPrecondition);
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert!(served.tools.list_tools(served.connection(1, Some(PID))).is_ok());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_session_has_no_token_and_its_tree_is_no_sessions_any_more() {
    let host = Host::start().await;
    // The tree is not proved gone: it stays refused as a client and is no session's.
    let unproved = fugue_process::StopProof { status: fugue_process::StopStatus::Unknown, reason: fugue_process::Reason::GroupNotEmpty };
    *host.vendor.close_proof.lock().unwrap() = Some(unproved);
    let (session, token) = started(&host, "start-1", PID).await;
    let served = Served::over(&host);
    served.attach(1, &token, Some(PID)).await.unwrap();
    host.service.close_command("close-1", &session).await.unwrap();
    assert_eq!(served.refusals(1).await, [ErrorCode::PermissionDenied; 3]);
    assert!(served.attach(2, &token, Some(PID)).await.is_err());
    assert!(host.service.owns_peer(PID).await.unwrap(), "the leftover tree is still no client");
    assert!(!host.service.session_owns_peer(&session, PID).await.unwrap(), "a retained tree is taken for the session's");
    host.stop().await;
}

/// A requested close, as of a host stop or a turn that was not recorded: the token goes before the
/// process does.
#[tokio::test(flavor = "multi_thread")]
async fn the_request_to_close_ends_the_token_at_once() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    host.vendor.close_gate.hold();
    let live = host.service.live(&session).unwrap();
    live.request_close(CloseReason::ActorFailure);
    assert_eq!(host.service.tokens().verify(&token), None);
    host.vendor.close_gate.entered.notified().await;
    host.vendor.close_gate.release();
    live.wait().await;
    host.stop().await;
}

/// The run is held here, so that its being dropped cannot be what ends the token.
#[tokio::test(flavor = "multi_thread")]
async fn a_vendor_that_ends_by_itself_leaves_no_token() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    let live = host.service.live(&session).unwrap();
    assert!(host.service.tokens().verify(&token).is_some());
    host.vendor.crash();
    live.wait().await;
    assert_eq!(live.close_requested(), None, "no close was asked for");
    assert_eq!(host.service.tokens().verify(&token), None);
    host.stop().await;
}

#[tokio::test]
async fn a_start_that_times_out_discards_its_token() {
    let host = Host::start().await;
    *host.vendor.pid.lock().unwrap() = PID;
    host.vendor.start_gate.hold();
    let (service, workspace) = (Arc::clone(&host.service), host.data.workspace.clone());
    let start = tokio::spawn(async move { service.start(&workspace, "", start::Profile::default()).await });
    host.vendor.start_gate.entered.notified().await;
    let token = spec(&host).session_token;
    assert!(host.service.tokens().verify(&token).is_some());
    let frozen = freeze_time();
    tokio::time::advance(start::SPAWN_LIMIT + Duration::from_millis(2)).await;
    assert!(start.await.unwrap().is_err());
    assert_eq!(host.service.tokens().verify(&token), None);
    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_host_stop_ends_the_token_of_a_start_still_under_way() {
    let host = Host::start().await;
    *host.vendor.pid.lock().unwrap() = PID;
    host.vendor.start_gate.hold();
    let start = starting(&host);
    host.vendor.start_gate.entered.notified().await;
    let token = spec(&host).session_token;
    host.service.close(Duration::from_secs(10)).await;
    assert_eq!(host.service.tokens().verify(&token), None);
    host.vendor.start_gate.release();
    assert!(start.await.unwrap().is_err());
    assert_eq!(host.service.tokens().verify(&token), None);
    host.stop().await;
}

/// The code a call of no tool is refused with: the gate is asked before the name.
async fn calls(served: &Served, ctx: CallContext) -> ErrorCode {
    served.tools.call_tool(ctx, pb::CallToolRequest::default()).await.unwrap_err().code()
}

/// Until a start has succeeded, and for the token of a run that was never installed, no tool
/// answers. The handshake still reads the listing and the preamble.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_installed_run_of_a_session_reaches_its_tools() {
    let host = Host::start().await;
    *host.vendor.pid.lock().unwrap() = PID;
    host.vendor.start_gate.hold();
    let start = starting(&host);
    host.vendor.start_gate.entered.notified().await;
    let spec = spec(&host);
    let served = Served::over(&host);
    served.attach(1, &spec.session_token, Some(PID)).await.unwrap();
    let ctx = served.connection(1, Some(PID));
    assert!(served.tools.list_tools(ctx).is_ok() && served.tools.instructions(ctx).await.is_ok());
    assert_eq!(served.tools.tool_caller(ctx).unwrap_err().code(), ErrorCode::FailedPrecondition);
    assert_eq!(calls(&served, ctx).await, ErrorCode::FailedPrecondition);
    host.vendor.start_gate.release();
    start.await.unwrap().unwrap();
    assert_eq!(served.tools.tool_caller(ctx).unwrap().session_id, spec.session_id);
    assert_eq!(calls(&served, ctx).await, ErrorCode::NotFound);
    // Another run of the very session, with a token that works and attaches.
    let (other, _grant) = host.service.tokens().mint(&spec.session_id, "assistant", &host.data.workspace).unwrap();
    served.attach(2, &other, Some(PID)).await.unwrap();
    let ctx = served.connection(2, Some(PID));
    assert_eq!(served.tools.tool_caller(ctx).unwrap_err().code(), ErrorCode::FailedPrecondition);
    host.stop().await;
}
