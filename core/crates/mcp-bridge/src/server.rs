//! The MCP side: `initialize`, `ping`, `tools/list` and `tools/call`, proxied to the host. What the host
//! returns is tool data for the vendor's model, never an instruction to Fugue.

use std::borrow::Cow;
use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, InitializeRequestParams, InitializeResult,
    JsonObject, ListToolsResult, PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use tokio::sync::Semaphore;

use crate::input::InputState;
use crate::log;
use crate::session::Session;

/// Host calls running at once. One past it is refused, so a vendor cannot grow the bridge without bound.
pub const MAX_IN_FLIGHT: usize = 64;

const UNREACHABLE: &str = "the fugue host could not be reached";
const BUSY: &str = "too many fugue tool calls are already running";
const CANCELLED: &str = "the call was cancelled";

pub struct Bridge {
    session: Session,
    input: InputState,
    running: Semaphore,
}

impl Bridge {
    pub fn new(session: Session, input: InputState) -> Self {
        Self { session, input, running: Semaphore::new(MAX_IN_FLIGHT) }
    }

    /// Runs `call` until it ends, the vendor cancels the request or the input closes. Dropping the call
    /// resets its stream, which cancels it in the host.
    async fn until_cancelled<T>(&self, context: &RequestContext<RoleServer>, call: impl std::future::Future<Output = T>) -> Option<T> {
        tokio::select! {
            biased;
            () = self.input.closed() => None,
            () = context.ct.cancelled() => None,
            out = call => Some(out),
        }
    }
}

fn refusal(message: impl Into<String>) -> CallToolResponse {
    CallToolResult::error(vec![ContentBlock::text(message.into())]).into()
}

/// MCP needs an object schema; anything else the host holds becomes an open object.
fn schema_of(raw: &[u8]) -> Arc<JsonObject> {
    Arc::new(serde_json::from_slice::<JsonObject>(raw).unwrap_or_else(|_| {
        let mut object = JsonObject::new();
        object.insert("type".to_owned(), serde_json::Value::from("object"));
        object
    }))
}

impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("fugue", env!("CARGO_PKG_VERSION")))
            // The answer to a client that asks for a revision the bridge does not serve.
            .with_protocol_version(ProtocolVersion::V_2025_06_18)
    }

    /// Only the revisions with an `initialize` handshake: the bridge serves nothing of the later,
    /// per-request lifecycle.
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(ProtocolVersion::known_up_to(&ProtocolVersion::V_2025_11_25))
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        let mut answer = self.negotiate_initialize(&request)?;
        context.peer.set_peer_info(request);
        // A client may repeat `initialize`; past the limit the answer goes without instructions.
        let Ok(_slot) = self.running.try_acquire() else {
            return Ok(answer);
        };
        match self.until_cancelled(&context, self.session.instructions()).await {
            Some(Ok(text)) if !text.is_empty() => answer.instructions = Some(text),
            Some(Err(err)) => log::warn("fugue mcp-bridge could not fetch instructions", err.code),
            _ => {}
        }
        Ok(answer)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let Ok(_slot) = self.running.try_acquire() else {
            return Err(ErrorData::internal_error(BUSY, None));
        };
        let listed = match self.until_cancelled(&context, self.session.list_tools()).await {
            Some(Ok(tools)) => tools,
            Some(Err(err)) => return Err(ErrorData::internal_error(err.host_message.unwrap_or_else(|| UNREACHABLE.to_owned()), None)),
            None => return Err(ErrorData::internal_error(CANCELLED, None)),
        };
        let tools = listed
            .into_iter()
            .map(|tool| {
                let description = (!tool.description.is_empty()).then_some(Cow::Owned(tool.description));
                Tool::new_with_raw(tool.name, description, schema_of(&tool.input_schema))
            })
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    /// `rmcp` itself refuses a call without a name, or whose arguments are not an object, with -32602.
    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        if request.name.is_empty() {
            return Err(ErrorData::invalid_params("tools/call needs a tool name", None));
        }
        let arguments = match &request.arguments {
            Some(object) => serde_json::to_vec(object).map_err(|_| ErrorData::invalid_params("the arguments cannot be encoded", None))?,
            None => Vec::new(),
        };
        let Ok(_slot) = self.running.try_acquire() else {
            return Ok(refusal(BUSY));
        };
        let call = self.session.call_tool(request.name.into_owned(), arguments);
        Ok(match self.until_cancelled(&context, call).await {
            Some(Ok(answer)) => {
                let content = vec![ContentBlock::text(answer.text)];
                if answer.is_error {
                    CallToolResult::error(content).into()
                } else {
                    CallToolResult::success(content).into()
                }
            }
            // A host refusal is a tool result the model can read, as MCP asks of tool execution errors.
            Some(Err(err)) => refusal(err.host_message.unwrap_or_else(|| UNREACHABLE.to_owned())),
            None => refusal(CANCELLED),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_schema_that_is_not_an_object_falls_back() {
        let kept = schema_of(br#"{"type":"object","required":["a"]}"#);
        assert_eq!(serde_json::Value::Object((*kept).clone()), serde_json::json!({"type":"object","required":["a"]}));
        for raw in [&b""[..], b"not json", b"[1]", b"{\"type\":"] {
            let schema = schema_of(raw);
            assert_eq!(serde_json::Value::Object((*schema).clone()), serde_json::json!({"type":"object"}));
        }
    }
}
