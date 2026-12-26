//! The four memory tools of a session and what it is told at its start. Who the session is comes
//! from its token and its stored record, never from an argument.

use fugue_memory::{AgentSession, ToolName};
use fugue_platform::errcode::{self, Code};
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{CallContext, RpcResult};
use fugue_vendorstore::Session as Record;
use serde_json::Value;

use super::confirm::{Arguments, Asked};
use super::rpc::{denied, ended, refused, SessionTools};
use super::tokens::SessionBinding;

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

fn arguments_of(sent: Vec<u8>) -> RpcResult<Arguments> {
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
    /// The four tools, by name, whatever the approval mode of the session.
    pub(crate) fn list_tools(&self, ctx: CallContext) -> RpcResult<pb::ListToolsResponse> {
        self.attached(ctx)?;
        let mut names = ToolName::ALL;
        names.sort_by_key(|name| name.as_str());
        let tools = names.into_iter().map(|name| {
            let tool = name.tool();
            let input_schema = tool.input_schema.as_bytes().to_vec();
            pb::Tool { name: tool.name.to_owned(), description: tool.description, input_schema, ..Default::default() }
        });
        Ok(pb::ListToolsResponse { tools: tools.collect(), ..Default::default() })
    }

    pub(crate) async fn call_tool(&self, ctx: CallContext, req: pb::CallToolRequest) -> RpcResult<pb::CallToolResponse> {
        let binding = self.tool_caller(ctx)?;
        let tool = ToolName::parse(&req.name).ok_or_else(not_available)?;
        let arguments = arguments_of(req.arguments)?;
        let plan = tool.plan(&arguments.text).map_err(|_| denied(Code::InvalidArgument, NOT_VALID))?;
        // Read once: the policy, the card and the call see one session.
        let record = self.record(&binding).await?.ok_or_else(ended)?;
        let asked = Asked { binding: &binding, record: &record, tool, plan, arguments: &arguments };
        let instead = self.gate(asked).await?;
        // Asked again right before the tool runs, after the wait for a card too: the gate
        // answers for one moment alone.
        self.tool_caller(ctx)?;
        if let Some(instead) = instead {
            return Ok(instead);
        }
        let session = AgentSession { id: record.id, role: record.role, workspace_id: record.workspace_id };
        let (text, is_error) = match self.tools.run(&session, tool, &arguments.text).await {
            Ok(text) => (text, false),
            Err(failure) => (errcode::expose(&failure.error).1, true),
        };
        Ok(answer(self.released(&text).await?, is_error))
    }

    /// The preamble and the overview of the session's workspace, as the Go host writes them.
    pub(crate) async fn instructions(&self, ctx: CallContext) -> RpcResult<pb::GetInstructionsResponse> {
        let binding = self.attached(ctx)?;
        // The bridge asks while the vendor still starts, before the session is recorded: then the
        // workspace its token was minted for stands in.
        let workspace_id = match self.record(&binding).await? {
            Some(record) => record.workspace_id,
            None => binding.workspace_id,
        };
        let session = AgentSession { id: binding.session_id, role: binding.role, workspace_id };
        let text = self.tools.instructions(&session).await.map_err(|failure| refused(&failure.error))?;
        let instructions = self.released(&text).await?;
        self.attached(ctx)?;
        Ok(pb::GetInstructionsResponse { instructions, ..Default::default() })
    }

    /// The stored record of the session; `None` when there is none yet.
    async fn record(&self, binding: &SessionBinding) -> RpcResult<Option<Record>> {
        match self.transcripts.records().snapshot(&binding.session_id).await {
            Ok(record) => Ok(Some(record)),
            Err(err) if err.code() == Code::NotFound => Ok(None),
            Err(err) => Err(refused(&err)),
        }
    }
}
