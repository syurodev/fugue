//! The session principal's connection to `SessionToolService`: attach once, then list and call.

use std::path::Path;
use std::time::Duration;

use fugue_proto::generated::fugue::sessiontools::v1::{
    AttachRequest, AttachResponse, CallToolRequest, CallToolResponse, GetInstructionsRequest, GetInstructionsResponse, ListToolsRequest,
    ListToolsResponse, Tool,
};
use fugue_rpc::{CallError, RpcResult, UnixChannel};

use crate::token::SessionToken;

const ATTACH: &str = "/fugue.sessiontools.v1.SessionToolService/Attach";
const LIST_TOOLS: &str = "/fugue.sessiontools.v1.SessionToolService/ListTools";
const CALL_TOOL: &str = "/fugue.sessiontools.v1.SessionToolService/CallTool";
const GET_INSTRUCTIONS: &str = "/fugue.sessiontools.v1.SessionToolService/GetInstructions";

/// The most one answer of the host may hold.
const MAX_ANSWER_BYTES: usize = 32 << 20;
const ATTACH_TIMEOUT: Duration = Duration::from_secs(10);
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
const INSTRUCTIONS_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Session {
    channel: UnixChannel,
}

/// Why the bridge could not attach; `code` is safe to log.
pub struct AttachError {
    pub code: &'static str,
}

impl Session {
    pub async fn attach(socket: &Path, token: &SessionToken) -> Result<Self, AttachError> {
        let connected: RpcResult<UnixChannel> = UnixChannel::connect(socket, MAX_ANSWER_BYTES).await;
        let channel = connected.map_err(|err| AttachError { code: err.code().as_str() })?;
        let request = AttachRequest { session_token: token.reveal().to_owned(), ..Default::default() };
        channel.unary::<_, AttachResponse>(ATTACH, request, Some(ATTACH_TIMEOUT)).await.map_err(|err| AttachError { code: err.code })?;
        Ok(Self { channel })
    }

    pub async fn list_tools(&self) -> Result<Vec<Tool>, CallError> {
        let answer: ListToolsResponse = self.channel.unary(LIST_TOOLS, ListToolsRequest::default(), Some(LIST_TIMEOUT)).await?;
        Ok(answer.tools)
    }

    /// No time limit: the host answers once the user has decided.
    pub async fn call_tool(&self, name: String, arguments: Vec<u8>) -> Result<CallToolResponse, CallError> {
        let request = CallToolRequest { name, arguments, ..Default::default() };
        self.channel.unary(CALL_TOOL, request, None).await
    }

    pub async fn instructions(&self) -> Result<String, CallError> {
        let answer: GetInstructionsResponse =
            self.channel.unary(GET_INSTRUCTIONS, GetInstructionsRequest::default(), Some(INSTRUCTIONS_TIMEOUT)).await?;
        Ok(answer.instructions)
    }
}
