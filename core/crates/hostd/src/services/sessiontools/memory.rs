//! The four memory tools of a session and what it is told at its start. Who the session is comes
//! from its token and its stored record, never from an argument.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fugue_memory::{AgentSession, AgentTools, ToolName};
use fugue_platform::errcode::{self, Code};
use fugue_platform::ids::OsRandom;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{CallContext, RpcError, RpcResult};
use fugue_vault::{Snapshot, State as VaultState};
use fugue_vendorstore::Session as Record;
use serde_json::Value;

use super::confirm::{Approval, Arguments, Asked, Judged};
use super::group;
use super::rpc::{denied, ended, refused, SessionTools};
use super::run::held;
use super::tokens::SessionBinding;
use super::views;

/// The most the arguments of a call may be, before they are read. A write of this size is shown in
/// full on its card, whatever it holds.
pub(super) const ARGUMENTS_MAX_BYTES: usize = 32 << 10;

const NOT_JSON: &str = "the tool arguments are not valid JSON";
const NOT_VALID: &str = "the tool arguments are not valid";

fn not_available() -> fugue_rpc::RpcError {
    denied(Code::NotFound, "the tool is not available to this session")
}

/// What a tool answers. A failure is never without words: the model's API refuses an empty one, and
/// with it every later message of the conversation.
pub(super) fn answer(text: String, is_error: bool) -> pb::CallToolResponse {
    let text = match is_error && text.trim().is_empty() {
        true => "the tool call failed".to_owned(),
        false => text,
    };
    pb::CallToolResponse { text, is_error, ..Default::default() }
}

/// The unlock a read was let in under.
struct Admitted {
    vault: Snapshot,
    /// How often the kept indexes had been dropped just before.
    dropped: u64,
}

/// Tells the commit of a write that its caller no longer waits.
#[derive(Default)]
struct Caller {
    gone: Arc<AtomicBool>,
}

impl Drop for Caller {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::SeqCst);
    }
}

pub(super) fn arguments_of(sent: Vec<u8>) -> RpcResult<Arguments> {
    if sent.len() > ARGUMENTS_MAX_BYTES {
        return Err(denied(Code::InvalidArgument, "the tool arguments are too large"));
    }
    let text = match String::from_utf8(sent) {
        Ok(text) if text.is_empty() => "{}".to_owned(),
        Ok(text) => text,
        Err(_) => return Err(denied(Code::InvalidArgument, NOT_JSON)),
    };
    // The parse errors are dropped: they may quote the arguments.
    match serde_json::from_str(&text).map_err(|_| denied(Code::InvalidArgument, NOT_JSON))? {
        Value::Object(fields) => Ok(Arguments { text, fields }),
        _ => Err(denied(Code::InvalidArgument, NOT_VALID)),
    }
}

impl SessionTools {
    /// The memory tools by name, the image tool and the groups of the role, whatever the approval
    /// mode of the session.
    pub(crate) fn list_tools(&self, ctx: CallContext) -> RpcResult<pb::ListToolsResponse> {
        let binding = self.attached(ctx)?;
        let mut names = ToolName::ALL;
        names.sort_by_key(|name| name.as_str());
        let tools = names.into_iter().map(|name| {
            let tool = name.tool();
            let input_schema = tool.input_schema.as_bytes().to_vec();
            pb::Tool { name: tool.name.to_owned(), description: tool.description, input_schema, ..Default::default() }
        });
        let mut tools: Vec<pb::Tool> = tools.collect();
        if self.vendors.image_limits().is_some() {
            tools.push(views::tool());
        }
        tools.extend(self.vendors.tokens().groups().tools(&binding.role).into_iter().map(group::wire));
        Ok(pb::ListToolsResponse { tools, ..Default::default() })
    }

    pub(crate) async fn call_tool(self: &Arc<Self>, ctx: CallContext, req: pb::CallToolRequest) -> RpcResult<pb::CallToolResponse> {
        let binding = match self.tool_caller(ctx) {
            Ok(binding) => binding,
            Err(err) => {
                if let Some(conn) = ctx.conn_id() {
                    if let Ok(b) = self.state.session_binding(conn) {
                        if let Some((group, tool)) = self.vendors.tokens().groups().find(&b.role, &req.name) {
                            let code = if self.vault.snapshot().state != VaultState::Unlocked {
                                Code::VendorVaultLocked
                            } else {
                                Code::PermissionDenied
                            };
                            group.on_refused(&b, tool, code).await;
                        }
                    }
                }
                return Err(err);
            }
        };
        if req.name == views::VIEW_IMAGE {
            return self.view_image(ctx, binding, req.arguments).await;
        }
        if let Some((group, tool)) = self.vendors.tokens().groups().find(&binding.role, &req.name) {
            return self.call_group(ctx, binding, group, tool, req.arguments).await;
        }
        let tool = ToolName::parse(&req.name).ok_or_else(not_available)?;
        let arguments = arguments_of(req.arguments)?;
        let plan = tool.plan(&arguments.text).map_err(|_| denied(Code::InvalidArgument, NOT_VALID))?;
        let limits = self.vendors.tokens().limits(&binding).ok_or_else(ended)?;
        let mut slot = limits.slot().await?;
        // It may have waited for its turn.
        self.tool_caller(ctx)?;
        let (tools, shared) = (Arc::clone(self), Arc::clone(&limits));
        let judged = held(&slot, async move {
            // Read once: the policy, the card and the call see one session.
            let record = tools.record(&binding).await?.ok_or_else(ended)?;
            let asked = Asked { binding, record, tool, plan, arguments, limits: shared };
            let judged = tools.judge(&asked).await?;
            Ok::<_, RpcError>((Arc::new(asked), judged))
        });
        let (asked, judged) = judged.await??;
        let (record, approval) = match judged {
            Judged::Instead(instead) => {
                self.tool_caller(ctx)?;
                return Ok(instead);
            }
            Judged::Run(approval) => (asked.record.clone(), approval),
            Judged::Ask(spec, shown) => {
                // A call that waits for its card holds no place.
                drop(slot);
                if let Some(instead) = self.wait(&asked, *spec).await? {
                    self.tool_caller(ctx)?;
                    return Ok(instead);
                }
                slot = limits.slot_after_card().await?;
                let (tools, carded) = (Arc::clone(self), Arc::clone(&asked));
                match held(&slot, async move { tools.after_card(&carded).await }).await?? {
                    Ok(record) => (record, Approval::Card(shown)),
                    Err(instead) => return Ok(instead),
                }
            }
        };
        // Asked again right before the tool runs: what came before answers for one moment alone.
        self.tool_caller(ctx)?;
        let caller = Caller::default();
        let run = Arc::clone(self).run_tool(asked, record, approval, Arc::clone(&caller.gone));
        let done = held(&slot, run).await??;
        if done.is_error {
            // A call the commit refused because the session ended says so.
            self.tool_caller(ctx)?;
        }
        Ok(done)
    }

    /// Runs the tool. A write is answered in words of the host alone once it is committed, so that
    /// nothing can turn a write that landed into a failure.
    async fn run_tool(
        self: Arc<Self>,
        asked: Arc<Asked>,
        record: Record,
        approval: Approval,
        gone: Arc<AtomicBool>,
    ) -> RpcResult<pb::CallToolResponse> {
        let session = asked.session(&record);
        let write = asked.plan.is_some();
        let admitted = self.masking().await?;
        let tools = match write {
            true => AgentTools::new(self.memory.committing_with(self.commit_gate(&asked, approval, gone)), Arc::new(OsRandom)),
            false => AgentTools::new(self.reading.admitted(admitted.dropped), Arc::new(OsRandom)),
        };
        let (text, failed) = match tools.run(&session, asked.tool, &asked.arguments.text).await {
            Ok(text) if write => return Ok(answer(text, false)),
            Ok(text) => (text, false),
            Err(failure) => (errcode::expose(&failure.error).1, true),
        };
        let text = self.released(&text).await?;
        // Looked at after the masking: nothing of the call is from another unlock.
        self.unlocked_since(&admitted)?;
        Ok(answer(text, failed))
    }

    /// Loads the values a read masks each field with. A read is released only when
    /// [`SessionTools::unlocked_since`] holds for what this returns: under a lock there is no
    /// value to mask.
    async fn masking(&self) -> RpcResult<Admitted> {
        // In this order: a lock after the vault was looked at has dropped the indexes since, so
        // no index of this read is kept.
        let dropped = self.reading.masked_indexes().forgotten();
        let vault = self.vault.snapshot();
        if vault.state != VaultState::Unlocked || self.transcripts.mask().ready().await.is_err() {
            return Err(self.unreleased());
        }
        Ok(Admitted { vault, dropped })
    }

    fn unlocked_since(&self, admitted: &Admitted) -> RpcResult<()> {
        match self.vault.snapshot() == admitted.vault {
            true => Ok(()),
            false => Err(self.unreleased()),
        }
    }

    /// The preamble and the overview of the session's workspace, as the Go host writes them.
    pub(crate) async fn instructions(self: &Arc<Self>, ctx: CallContext) -> RpcResult<pb::GetInstructionsResponse> {
        let binding = self.attached(ctx)?;
        let limits = self.vendors.tokens().limits(&binding).ok_or_else(ended)?;
        let slot = limits.slot().await?;
        self.attached(ctx)?;
        let tools = Arc::clone(self);
        let told = held(&slot, async move {
            // The bridge asks while the vendor still starts, before the session is recorded: then
            // the workspace its token was minted for stands in.
            let workspace_id = match tools.record(&binding).await? {
                Some(record) => record.workspace_id,
                None => binding.workspace_id,
            };
            let session = AgentSession { id: binding.session_id, role: binding.role, workspace_id };
            let admitted = tools.masking().await?;
            let text = tools.tools.instructions(&session).await.map_err(|failure| refused(&failure.error))?;
            let text = tools.released(&text).await?;
            tools.unlocked_since(&admitted)?;
            Ok(text)
        });
        let instructions = told.await??;
        self.attached(ctx)?;
        Ok(pb::GetInstructionsResponse { instructions, ..Default::default() })
    }

    /// The stored record of the session; `None` when there is none yet.
    pub(super) async fn record(&self, binding: &SessionBinding) -> RpcResult<Option<Record>> {
        match self.transcripts.records().snapshot(&binding.session_id).await {
            Ok(record) => Ok(Some(record)),
            Err(err) if err.code() == Code::NotFound => Ok(None),
            Err(err) => Err(refused(&err)),
        }
    }
}
