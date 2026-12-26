//! The calls of `fugue.sessiontools.v1.SessionToolService`, the port of `session_handler.go`.
//!
//! Who may call: `Attach` a connection that has not said hello, from a process of the tree of the
//! very session its token names; every other call an attached connection, while its token works.
//! All of them need an unlocked vault. A token or a peer is refused in one set of words, which do
//! not tell why. `AcquireHeavySlot` is not served.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{CallContext, ConnectionId, RpcError, RpcResult, RpcRouter};
use fugue_vault::{State as VaultState, Vault};

use super::tokens::SessionBinding;
use crate::errors::rpc_error;
use crate::services::vendor::VendorSessions;
use crate::services::Core;
use crate::state::HostState;

const SERVICE: &str = "fugue.sessiontools.v1.SessionToolService";
/// `SessionToolMaxBytes`: of `CallTool` alone, the one call that carries arguments.
const CALL_MAX_BYTES: usize = 512 << 10;

fn denied(code: Code, message: &'static str) -> RpcError {
    rpc_error(&Error::new(code, message))
}

fn not_valid() -> RpcError {
    denied(Code::PermissionDenied, "the session token is not valid")
}

fn ended() -> RpcError {
    denied(Code::PermissionDenied, "the session token is no longer valid")
}

fn connection(ctx: CallContext) -> RpcResult<ConnectionId> {
    ctx.conn_id().ok_or_else(|| denied(Code::Internal, "the connection state is missing"))
}

pub(crate) struct SessionTools {
    state: Arc<HostState>,
    vault: Vault,
    vendors: Arc<VendorSessions>,
}

impl SessionTools {
    pub(crate) fn new(state: Arc<HostState>, vault: Vault, vendors: Arc<VendorSessions>) -> Self {
        Self { state, vault, vendors }
    }

    fn unlocked(&self) -> RpcResult<()> {
        match self.vault.snapshot().state {
            VaultState::Unlocked => Ok(()),
            _ => Err(denied(Code::VendorVaultLocked, "the vault is locked")),
        }
    }

    /// The binding of an attached connection, while its token works.
    fn attached(&self, ctx: CallContext) -> RpcResult<SessionBinding> {
        let binding = self.state.session_binding(connection(ctx)?)?;
        self.unlocked()?;
        match self.vendors.tokens().live(&binding) {
            true => Ok(binding),
            false => Err(ended()),
        }
    }

    /// The gate of every tool: an attached connection of the run that is installed and live.
    /// Until the start of a vendor has succeeded, and so while a failed one is being stopped,
    /// only the listing and the preamble answer.
    pub(crate) fn tool_caller(&self, ctx: CallContext) -> RpcResult<SessionBinding> {
        let binding = self.attached(ctx)?;
        match self.vendors.runs(&binding) {
            true => Ok(binding),
            false => Err(denied(Code::VendorSessionState, "the session is not running")),
        }
    }

    pub(crate) async fn attach(&self, ctx: CallContext, mut req: pb::AttachRequest) -> RpcResult<pb::AttachResponse> {
        // Wrapped first, so that it is wiped whatever refuses the call.
        let token = Secret::new(std::mem::take(&mut req.session_token));
        let conn = connection(ctx)?;
        self.state.require_open(conn)?;
        let binding = self.vendors.tokens().verify(&token).ok_or_else(not_valid)?;
        let pid = ctx.peer_cred().and_then(|peer| peer.pid).filter(|pid| *pid > 0).ok_or_else(not_valid)?;
        match self.vendors.session_owns_peer(&binding.session_id, pid).await {
            Ok(true) => {}
            _ => return Err(not_valid()),
        }
        // Asked after the check, which may have waited for a spawn: meanwhile the vault may have
        // locked and the session ended.
        self.unlocked()?;
        let revoked = self.vendors.tokens().revocation(&binding).ok_or_else(not_valid)?;
        let answer = pb::AttachResponse { session_id: binding.session_id.clone(), role: binding.role.clone(), ..Default::default() };
        self.state.attach_session(conn, binding, revoked)?;
        Ok(answer)
    }

    /// No tool is served yet.
    pub(crate) fn list_tools(&self, ctx: CallContext) -> RpcResult<pb::ListToolsResponse> {
        self.attached(ctx)?;
        Ok(pb::ListToolsResponse::default())
    }

    pub(crate) fn call_tool(&self, ctx: CallContext) -> RpcResult<pb::CallToolResponse> {
        self.tool_caller(ctx)?;
        Err(denied(Code::NotFound, "the tool is not available to this session"))
    }

    pub(crate) fn instructions(&self, ctx: CallContext) -> RpcResult<pb::GetInstructionsResponse> {
        self.attached(ctx)?;
        Ok(pb::GetInstructionsResponse { instructions: fugue_memory::instructions_preamble(), ..Default::default() })
    }
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>) -> RpcResult<RpcRouter> {
    let tools = Arc::new(SessionTools::new(Arc::clone(&core.state), core.vault.clone(), Arc::clone(&core.vendors)));
    let (attach, list, call) = (Arc::clone(&tools), Arc::clone(&tools), Arc::clone(&tools));
    let router = router
        .route_unary(SERVICE, "Attach", move |ctx, req: pb::AttachRequest| {
            let tools = Arc::clone(&attach);
            async move { tools.attach(ctx, req).await }
        })
        .route_unary(SERVICE, "ListTools", move |ctx, _: pb::ListToolsRequest| {
            let tools = Arc::clone(&list);
            async move { tools.list_tools(ctx) }
        })
        .route_unary(SERVICE, "CallTool", move |ctx, _: pb::CallToolRequest| {
            let tools = Arc::clone(&call);
            async move { tools.call_tool(ctx) }
        })
        .route_unary(SERVICE, "GetInstructions", move |ctx, _: pb::GetInstructionsRequest| {
            let tools = Arc::clone(&tools);
            async move { tools.instructions(ctx) }
        });
    router.with_message_limit(SERVICE, "CallTool", CALL_MAX_BYTES)
}
