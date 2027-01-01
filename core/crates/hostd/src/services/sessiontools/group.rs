//! Tools of a session that never ask the user. A group brings its definitions, the role it is
//! for, its argument limit and what a call does. `ListTools`, `CallTool` and the pre-approved
//! names of a start go over the one list of groups.

use std::sync::{Arc, PoisonError, RwLock};

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{CallContext, RpcResult};
use futures::future::BoxFuture;
use tokio_util::sync::CancellationToken;

use super::memory::answer;
use super::rpc::{denied, ended, SessionTools};
use super::run::held;
use super::tokens::SessionBinding;

/// One tool as an agent is told about it.
pub(crate) struct Tool {
    pub(crate) name: &'static str,
    pub(crate) description: String,
    /// A JSON schema.
    pub(crate) input_schema: &'static str,
}

/// What a call answers.
pub(crate) struct Outcome {
    pub(crate) text: String,
    pub(crate) is_error: bool,
    /// Set by a call that cannot answer yet; `text` is then not sent.
    pub(crate) later: Option<Later>,
    /// Done once the answer is on its way: never for a call that was dropped before.
    pub(crate) sent: Option<Box<dyn FnOnce() + Send>>,
}

/// What a call still waits for: `ready`, which holds no place of the run and is dropped with the
/// call, and then the same tool again with `arguments`.
pub(crate) struct Later {
    pub(crate) ready: BoxFuture<'static, ()>,
    pub(crate) arguments: Vec<u8>,
}

/// A group is pre-approved as a whole, so its tools change nothing (screens shown to the user,
/// or read-only database queries that never save, delete or modify anything).
pub(crate) trait ToolGroup: Send + Sync {
    fn tools(&self) -> Vec<Tool>;
    /// Whether a session of this role has the tools. The role is the host's, from the token.
    fn available(&self, role: &str) -> bool;
    /// The most bytes the arguments of `tool` may be.
    fn arguments_limit(&self, tool: &str) -> usize;
    fn call<'a>(
        &'a self,
        caller: &'a SessionBinding,
        tool: &'static str,
        arguments: Vec<u8>,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Outcome>;
    /// Continues a call after [`Later::ready`] completes. Receives the host-generated `arguments`
    /// from [`Later`], never from the model. Defaults to [`Self::call`].
    fn resume<'a>(
        &'a self,
        caller: &'a SessionBinding,
        tool: &'static str,
        arguments: Vec<u8>,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        self.call(caller, tool, arguments, cancel)
    }
    /// Called when `call_group` refuses a call before invoking [`Self::call`].
    fn on_refused<'a>(&'a self, _caller: &'a SessionBinding, _tool: &'static str, _code: Code) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
    /// Called when a deferred call cannot proceed to [`Self::resume`] after [`Later::ready`] ends
    /// or if the call is dropped before [`Self::resume`] starts.
    fn on_later_dropped(&self, _caller: &SessionBinding, _tool: &'static str, _arguments: &[u8]) {}
}

struct LaterDropGuard<'a> {
    group: &'a Arc<dyn ToolGroup>,
    caller: &'a SessionBinding,
    tool: &'static str,
    arguments: &'a [u8],
    active: bool,
}

impl Drop for LaterDropGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            self.group.on_later_dropped(self.caller, self.tool, self.arguments);
        }
    }
}

#[derive(Default)]
pub(crate) struct ToolGroups(RwLock<Vec<Arc<dyn ToolGroup>>>);

impl ToolGroups {
    pub(crate) fn add(&self, group: Arc<dyn ToolGroup>) {
        self.0.write().unwrap_or_else(PoisonError::into_inner).push(group);
    }

    fn of(&self, role: &str) -> Vec<Arc<dyn ToolGroup>> {
        let groups = self.0.read().unwrap_or_else(PoisonError::into_inner);
        groups.iter().filter(|group| group.available(role)).cloned().collect()
    }

    /// The tools a session of this role has.
    pub(crate) fn tools(&self, role: &str) -> Vec<Tool> {
        self.of(role).iter().flat_map(|group| group.tools()).collect()
    }

    /// The group that serves `name` to this role, with the name as the group declares it.
    pub(crate) fn find(&self, role: &str, name: &str) -> Option<(Arc<dyn ToolGroup>, &'static str)> {
        self.of(role).into_iter().find_map(|group| {
            let declared = group.tools().into_iter().find(|tool| tool.name == name)?.name;
            Some((group, declared))
        })
    }
}

pub(super) fn wire(tool: Tool) -> pb::Tool {
    let input_schema = tool.input_schema.as_bytes().to_vec();
    pb::Tool { name: tool.name.to_owned(), description: tool.description, input_schema, ..Default::default() }
}

impl SessionTools {
    /// One call of a group's tool, in a place of the run like every other call.
    pub(super) async fn call_group(
        &self,
        ctx: CallContext,
        binding: SessionBinding,
        group: Arc<dyn ToolGroup>,
        tool: &'static str,
        arguments: Vec<u8>,
    ) -> RpcResult<pb::CallToolResponse> {
        if arguments.len() > group.arguments_limit(tool) {
            group.on_refused(&binding, tool, Code::InvalidArgument).await;
            return Err(denied(Code::InvalidArgument, "the tool arguments are too large"));
        }
        let Some(limits) = self.vendors.tokens().limits(&binding) else {
            group.on_refused(&binding, tool, Code::PermissionDenied).await;
            return Err(ended());
        };
        let slot = match limits.slot().await {
            Ok(slot) => slot,
            Err(err) => {
                group.on_refused(&binding, tool, Code::Unavailable).await;
                return Err(err);
            }
        };
        // It may have waited for its turn.
        if let Err(err) = self.tool_caller(ctx) {
            group.on_refused(&binding, tool, Code::PermissionDenied).await;
            return Err(err);
        }
        let cancel = CancellationToken::new();
        let _drop_cancel = cancel.clone().drop_guard();
        let (work, caller, tok) = (Arc::clone(&group), binding.clone(), cancel.clone());
        let mut outcome = held(&slot, async move { work.call(&caller, tool, arguments, tok).await }).await?;
        drop(slot);
        if let Some(later) = outcome.later.take() {
            let mut drop_guard = LaterDropGuard { group: &group, caller: &binding, tool, arguments: &later.arguments, active: true };
            later.ready.await;
            // The session may have ended meanwhile.
            if let Err(err) = self.tool_caller(ctx) {
                group.on_refused(&binding, tool, Code::PermissionDenied).await;
                return Err(err);
            }
            // As after a card: never refused for want of room in the queue.
            let slot = limits.slot_after_card().await?;
            drop_guard.active = false;
            drop(drop_guard);
            let tok = cancel.clone();
            let args = later.arguments;
            outcome = held(&slot, async move { group.resume(&binding, tool, args, tok).await }).await?;
        }
        if let Some(sent) = outcome.sent {
            sent();
        }
        Ok(answer(outcome.text, outcome.is_error))
    }
}
