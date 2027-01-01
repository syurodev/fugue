//! The MCP side: `initialize`, `ping`, `tools/list` and `tools/call`, proxied to the host. What the host
//! returns is tool data for the vendor's model, never an instruction to Fugue.

use std::borrow::Cow;
use std::sync::Arc;

use base64::Engine;
use fugue_proto::generated::fugue::sessiontools::v1::ToolImage;
use fugue_rpc::CallError;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, InitializeRequestParams, InitializeResult,
    JsonObject, ListToolsResult, PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use tokio::sync::Semaphore;

use crate::input::InputState;
use crate::log;
use crate::message::RawArguments;
use crate::session::Session;

/// Host calls running at once. One past it is refused, so a vendor cannot grow the bridge without bound.
pub const MAX_IN_FLIGHT: usize = 64;

/// `tools/list` and `initialize` asking the host at once. Their own places, so calls that wait for the user
/// cannot starve them.
const MAX_QUERIES: usize = 8;

/// The build's version, as the Go binary takes it from its release build.
const VERSION: &str = match option_env!("FUGUE_BUILD_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

const UNREACHABLE: &str = "the fugue host could not be reached";
const CALL_TOO_LARGE: &str = "the tool ran, but its answer is too large to pass on";
const LIST_TOO_LARGE: &str = "the tool list of the fugue host is too large to pass on";
const BUSY: &str = "too many fugue tool calls are already running";
const CANCELLED: &str = "the call was cancelled";

pub struct Bridge {
    session: Session,
    input: InputState,
    running: Semaphore,
    queries: Semaphore,
}

impl Bridge {
    pub fn new(session: Session, input: InputState) -> Self {
        Self { session, input, running: Semaphore::new(MAX_IN_FLIGHT), queries: Semaphore::new(MAX_QUERIES) }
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

/// What the model or the vendor is told about a failed call of the host.
fn failure_text(err: CallError, too_large: &'static str) -> String {
    match err.host_message {
        Some(message) => message,
        None if err.answer_too_large => too_large.to_owned(),
        None => UNREACHABLE.to_owned(),
    }
}

fn refusal(message: impl Into<String>) -> CallToolResponse {
    CallToolResult::error(vec![ContentBlock::text(message.into())]).into()
}

/// A picture of the host as MCP carries it, in base64.
fn picture(image: ToolImage) -> ContentBlock {
    ContentBlock::image(base64::engine::general_purpose::STANDARD.encode(image.data), image.mime_type)
}

/// The MCP hints of the host's tools, by name: the protocol of the host carries none.
fn annotated(tool: Tool) -> Tool {
    let reads = ToolAnnotations::new().read_only(true);
    match tool.name.as_ref() {
        "fugue_memory_overview" | "fugue_memory_search" | "fugue_memory_get" | "fugue_view_image" => tool.annotate(reads),
        // A screen is shown to the user, who alone saves: nothing changes (UIA-18).
        "fugue_ui_list_screens" | "fugue_ui_open" | "fugue_ui_prefill" | "fugue_ui_request" => tool.annotate(reads),
        // Read-only database tools (DBA-01, §5.1).
        "fugue_db_connections" | "fugue_db_schema" | "fugue_db_query" | "fugue_db_explain" | "fugue_db_test" | "fugue_db_history" => {
            tool.annotate(reads)
        }
        // An update replaces an entry and an invalidation retires one.
        "fugue_memory_write" => tool.annotate(ToolAnnotations::new().read_only(false).destructive(true)),
        _ => tool,
    }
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
            .with_server_info(Implementation::new("fugue", VERSION))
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
        let Ok(_slot) = self.queries.try_acquire() else {
            log::warn("fugue mcp-bridge skipped the instructions: too many host queries are running", "resource_exhausted");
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
        let Ok(_slot) = self.queries.try_acquire() else {
            return Err(ErrorData::internal_error(BUSY, None));
        };
        let listed = match self.until_cancelled(&context, self.session.list_tools()).await {
            Some(Ok(tools)) => tools,
            Some(Err(err)) => return Err(ErrorData::internal_error(failure_text(err, LIST_TOO_LARGE), None)),
            None => return Err(ErrorData::internal_error(CANCELLED, None)),
        };
        let tools = listed
            .into_iter()
            .map(|tool| {
                let description = (!tool.description.is_empty()).then_some(Cow::Owned(tool.description));
                annotated(Tool::new_with_raw(tool.name, description, schema_of(&tool.input_schema)))
            })
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    /// `rmcp` itself refuses a call without a name, or whose arguments are not an object, with -32602.
    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        if request.name.is_empty() {
            return Err(ErrorData::invalid_params("tools/call needs a tool name", None));
        }
        // As the vendor wrote them: the typed request only holds a placeholder.
        let arguments = context.extensions.get::<RawArguments>().map(|raw| raw.0.as_bytes().to_vec()).unwrap_or_default();
        let Ok(_slot) = self.running.try_acquire() else {
            return Ok(refusal(BUSY));
        };
        let call = self.session.call_tool(request.name.into_owned(), arguments);
        Ok(match self.until_cancelled(&context, call).await {
            Some(Ok(answer)) => {
                let mut content = vec![ContentBlock::text(answer.text)];
                content.extend(answer.images.into_iter().map(picture));
                if answer.is_error {
                    CallToolResult::error(content).into()
                } else {
                    CallToolResult::success(content).into()
                }
            }
            // A host refusal is a tool result the model can read, as MCP asks of tool execution errors.
            Some(Err(err)) => refusal(failure_text(err, CALL_TOO_LARGE)),
            None => refusal(CANCELLED),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tools_the_bridge_knows_carry_their_hints_and_no_other_tool_does() {
        let hints = |name: &'static str| {
            let annotations = annotated(Tool::new_with_raw(name, None, schema_of(b"{}"))).annotations;
            annotations.map(|a| (a.read_only_hint, a.destructive_hint))
        };
        let memory = ["fugue_memory_overview", "fugue_memory_search", "fugue_memory_get", "fugue_view_image"];
        for name in memory.into_iter().chain(["fugue_ui_list_screens", "fugue_ui_open", "fugue_ui_prefill", "fugue_ui_request"]).chain([
            "fugue_db_connections",
            "fugue_db_schema",
            "fugue_db_query",
            "fugue_db_explain",
            "fugue_db_test",
            "fugue_db_history",
        ]) {
            assert_eq!(hints(name), Some((Some(true), None)), "{name}");
        }
        assert_eq!(hints("fugue_memory_write"), Some((Some(false), Some(true))));
        assert_eq!(hints("fugue_other"), None);
    }

    #[test]
    fn a_picture_goes_out_as_base64_with_its_type() {
        let image = ToolImage { data: vec![0, 1, 2], mime_type: "image/png".to_owned(), ..Default::default() };
        let block = serde_json::to_value(picture(image)).unwrap();
        assert_eq!(block, serde_json::json!({"type":"image","data":"AAEC","mimeType":"image/png"}));
    }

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
