//! The calls of `fugue.sessiontools.v1.SessionToolService`, the port of `session_handler.go`.
//!
//! Who may call: `Attach` a connection that has not said hello, from a process of the tree of the
//! very session its token names; every other call an attached connection, while its token works.
//! All of them need an unlocked vault. A token or a peer is refused in one set of words, which do
//! not tell why. The tools are the four of workspace memory, the one that looks at an attached image (`views`) and
//! the groups that never ask (`group`); `AcquireHeavySlot` hands out a slot of
//! the host's (`heavy`). Calls that reach the database, and heavy commands, are limited per run
//! (`run`).

use std::sync::Arc;

use fugue_memory::{AgentTools, Memory};
use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{CallContext, ConnectionId, RpcError, RpcResult, RpcRouter};
use fugue_storage::Store;
use fugue_vault::{State as VaultState, Vault};

use super::db_tools::DbTools;
use super::tokens::SessionBinding;
use super::ui_tools::UiTools;
use crate::errors::rpc_error;
use crate::log::HostLogger;
use crate::services::database::agent::DbAgentTools;
use crate::services::heavy::{self, HeavySlots};
use crate::services::interaction::Approvals;
use crate::services::transcript::Transcripts;
use crate::services::ui::UiHost;
use crate::services::vendor::VendorSessions;
use crate::services::Core;
use crate::state::HostState;

const SERVICE: &str = "fugue.sessiontools.v1.SessionToolService";
/// `SessionToolMaxBytes`: of `CallTool` alone, the one call that carries arguments.
const CALL_MAX_BYTES: usize = 512 << 10;

pub(super) fn refused(error: &Error) -> RpcError {
    rpc_error(error)
}

pub(super) fn denied(code: Code, message: &'static str) -> RpcError {
    refused(&Error::new(code, message))
}

fn not_valid() -> RpcError {
    denied(Code::PermissionDenied, "the session token is not valid")
}

pub(super) fn ended() -> RpcError {
    denied(Code::PermissionDenied, "the session token is no longer valid")
}

fn connection(ctx: CallContext) -> RpcResult<ConnectionId> {
    ctx.conn_id().ok_or_else(|| denied(Code::Internal, "the connection state is missing"))
}

/// What the service is built from.
pub(crate) struct Ports {
    pub(crate) state: Arc<HostState>,
    pub(crate) vault: Vault,
    pub(crate) vendors: Arc<VendorSessions>,
    pub(crate) transcripts: Arc<Transcripts>,
    pub(crate) approvals: Arc<Approvals>,
    pub(crate) memory: Memory,
    /// The host's database, where the revision of a workspace's policy is.
    pub(crate) store: Arc<Store>,
    pub(crate) logger: Arc<HostLogger>,
}

pub(crate) struct SessionTools {
    pub(super) state: Arc<HostState>,
    pub(super) vault: Vault,
    pub(super) vendors: Arc<VendorSessions>,
    pub(super) transcripts: Arc<Transcripts>,
    pub(super) approvals: Arc<Approvals>,
    pub(super) memory: Memory,
    pub(super) store: Arc<Store>,
    pub(super) logger: Arc<HostLogger>,
    pub(super) tools: AgentTools,
    /// The memory the reads go through.
    pub(super) reading: Memory,
    /// Names the invocations.
    pub(super) ids: UuidV7,
    /// The masked indexes of the reads.
    #[cfg(test)]
    pub(crate) kept: fugue_memory::MaskedIndexes,
}

impl SessionTools {
    pub(crate) fn new(ports: Ports) -> Self {
        let Ports { state, vault, vendors, transcripts, approvals, memory, store, logger } = ports;
        // What a model reads is masked field by field; a write reads through `memory`.
        let mask = transcripts.mask();
        let read = memory.masking_with(Arc::new(move |text: &str| mask.redact(text).into_owned()));
        let indexes = read.masked_indexes();
        #[cfg(test)]
        let kept = indexes.clone();
        vault.register_lock_guard(move |snapshot| {
            if snapshot.state != VaultState::Unlocked {
                indexes.forget();
            }
        });
        let tools = AgentTools::new(read.clone(), Arc::new(OsRandom));
        let ids = UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom));
        Self {
            state,
            vault,
            vendors,
            transcripts,
            approvals,
            memory,
            store,
            logger,
            tools,
            reading: read,
            ids,
            #[cfg(test)]
            kept,
        }
    }

    pub(super) fn unlocked(&self) -> RpcResult<()> {
        match self.vault.snapshot().state {
            VaultState::Unlocked => Ok(()),
            _ => Err(denied(Code::VendorVaultLocked, "the vault is locked")),
        }
    }

    /// The binding of an attached connection, while its token works.
    pub(super) fn attached(&self, ctx: CallContext) -> RpcResult<SessionBinding> {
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
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>, slots: &Arc<HeavySlots>, ui: &Arc<UiHost>) -> RpcResult<RpcRouter> {
    core.vendors.tokens().groups().add(Arc::new(UiTools::new(Arc::clone(ui))));
    let db_agent = Arc::new(DbAgentTools::new(
        Arc::clone(&core.database),
        core.vault.clone(),
        core.transcripts.mask(),
        Arc::new(SystemClock),
        Arc::clone(&core.logger),
    ));
    core.vendors.tokens().groups().add(Arc::new(DbTools::new(
        db_agent,
        Arc::clone(&core.transcripts),
        Arc::clone(&core.approvals),
        core.vault.clone(),
        Arc::downgrade(core.vendors.tokens()),
    )));
    let tools = Arc::new(SessionTools::new(Ports {
        state: Arc::clone(&core.state),
        vault: core.vault.clone(),
        vendors: Arc::clone(&core.vendors),
        transcripts: Arc::clone(&core.transcripts),
        approvals: Arc::clone(&core.approvals),
        memory: core.memory.store().clone(),
        store: Arc::clone(&core.store),
        logger: Arc::clone(&core.logger),
    }));
    let (attach, list, call) = (Arc::clone(&tools), Arc::clone(&tools), Arc::clone(&tools));
    let (hold, slots) = (Arc::clone(&tools), Arc::clone(slots));
    let router = router
        .route_unary(SERVICE, "Attach", move |ctx, req: pb::AttachRequest| {
            let tools = Arc::clone(&attach);
            async move { tools.attach(ctx, req).await }
        })
        .route_unary(SERVICE, "ListTools", move |ctx, _: pb::ListToolsRequest| {
            let tools = Arc::clone(&list);
            async move { tools.list_tools(ctx) }
        })
        .route_unary(SERVICE, "CallTool", move |ctx, req: pb::CallToolRequest| {
            let tools = Arc::clone(&call);
            async move { tools.call_tool(ctx, req).await }
        })
        .route_server_stream(SERVICE, "AcquireHeavySlot", heavy::SEND_MAX_BYTES, move |ctx, _: pb::AcquireHeavySlotRequest| {
            let (tools, slots) = (Arc::clone(&hold), Arc::clone(&slots));
            async move { tools.heavy_slot(&slots, ctx).await }
        })
        .route_unary(SERVICE, "GetInstructions", move |ctx, _: pb::GetInstructionsRequest| {
            let tools = Arc::clone(&tools);
            async move { tools.instructions(ctx).await }
        });
    router.with_message_limit(SERVICE, "CallTool", CALL_MAX_BYTES)
}
