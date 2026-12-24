//! The controls of a running session (FUG-581): its context usage and its MCP servers (status, reconnect, toggle, sign-in).
//! Server names, category names, the model id and the sign-in address come from outside the host: everything is bounded
//! here, and a view draws it as plain text only. The sign-in address and the pasted callback address are secrets: their
//! `Debug` shows nothing, and the callback's copies made here are overwritten.

use zeroize::{Zeroize as _, Zeroizing};

use super::client::HostClient;
use super::error::LinkError;
use super::methods::{
    AUTHENTICATE_SESSION_MCP_RPC, GET_CONTEXT_USAGE_RPC, GET_SESSION_MCP_STATUS_RPC, RECONNECT_SESSION_MCP_RPC,
    SUBMIT_SESSION_MCP_OAUTH_CALLBACK_RPC, TOGGLE_SESSION_MCP_RPC,
};
use super::pb::vendors as pb;

/// The most context categories and MCP servers kept, as the host's own cap.
pub const MAX_CONTEXT_CATEGORIES: usize = 64;
pub const MAX_MCP_SERVERS: usize = 64;
/// The longest server name the host accepts in a write; a longer one is listed and cannot be acted on.
pub const MAX_MCP_NAME_BYTES: usize = 128;
/// The longest callback address the host accepts.
pub const MAX_CALLBACK_URL_BYTES: usize = 1024;
/// A longer sign-in address is not opened.
pub const MAX_AUTH_URL_BYTES: usize = 8 * 1024;
/// The characters of an outside name that are drawn.
const MAX_LABEL_CHARS: usize = 96;

/// One line of outside text: control characters become spaces and the end is cut.
fn label(text: &str) -> String {
    let mut out: String = text.chars().take(MAX_LABEL_CHARS).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if text.chars().nth(MAX_LABEL_CHARS).is_some() {
        out.push('…');
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextCategory {
    pub name: String,
    pub tokens: u64,
    /// Loaded only when needed.
    pub deferred: bool,
}

/// How full the context window is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextUsage {
    pub model: String,
    pub used: u64,
    pub window: u64,
    /// 0 to 100.
    pub percent: u8,
    pub categories: Vec<ContextCategory>,
    /// The tokens at which the vendor compacts by itself; 0 when it does not or does not say.
    pub auto_compact_at: u64,
}

fn count(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

/// The host's percentage, or the share of the window when it gave none.
fn percent(reported: f64, used: u64, window: u64) -> u8 {
    let value = if reported.is_finite() && reported > 0.0 {
        reported
    } else if window > 0 {
        used as f64 / window as f64 * 100.0
    } else {
        0.0
    };
    value.round().clamp(0.0, 100.0) as u8
}

impl From<pb::GetContextUsageResponse> for ContextUsage {
    fn from(r: pb::GetContextUsageResponse) -> Self {
        let (used, window) = (count(r.used_tokens), count(r.window_tokens));
        Self {
            model: label(&r.model),
            used,
            window,
            percent: percent(r.percentage, used, window),
            categories: r
                .categories
                .into_iter()
                .take(MAX_CONTEXT_CATEGORIES)
                .map(|c| ContextCategory { name: label(&c.name), tokens: count(c.tokens), deferred: c.deferred })
                .collect(),
            auto_compact_at: if r.auto_compact_enabled { count(r.auto_compact_at) } else { 0 },
        }
    }
}

/// The vendor's status word as a state. A word this client does not know is `Unknown`; the word itself is not kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpState {
    Connected,
    /// The server is starting.
    Connecting,
    NeedsAuth,
    Failed,
    Disabled,
    Unknown,
}

impl McpState {
    fn parse(status: &str) -> Self {
        match status.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "connected" => Self::Connected,
            "pending" => Self::Connecting,
            // The Claude adapter forwards the CLI's own word, which is the longer one.
            "needs-auth" | "needs-authentication" => Self::NeedsAuth,
            "failed" | "error" => Self::Failed,
            "disabled" => Self::Disabled,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServer {
    /// What a write names the server by. Empty when the name cannot be sent back.
    pub name: String,
    /// The name to draw.
    pub label: String,
    pub state: McpState,
}

impl McpServer {
    pub fn new(name: &str, status: &str) -> Self {
        let sendable = !name.trim().is_empty() && name.len() <= MAX_MCP_NAME_BYTES && !name.chars().any(char::is_control);
        Self { name: if sendable { name.to_owned() } else { String::new() }, label: label(name), state: McpState::parse(status) }
    }
}

fn servers(list: Vec<pb::McpServerStatus>) -> Vec<McpServer> {
    list.into_iter().take(MAX_MCP_SERVERS).map(|s| McpServer::new(&s.name, &s.status)).collect()
}

/// What starting a sign-in gave: the vendor's address, unchecked, and whether the user pastes the address they land on.
#[derive(Clone, PartialEq, Eq)]
pub struct McpAuth {
    pub url: String,
    pub callback_expected: bool,
}

impl McpAuth {
    fn new(url: String, callback_expected: bool) -> Self {
        let url = if url.len() > MAX_AUTH_URL_BYTES { String::new() } else { url };
        Self { url, callback_expected }
    }
}

impl std::fmt::Debug for McpAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpAuth").field("callback_expected", &self.callback_expected).finish_non_exhaustive()
    }
}

/// The address the user pasted after signing in. It carries the authorization code: never shown, logged or kept.
pub struct CallbackUrl(Zeroizing<String>);

impl CallbackUrl {
    /// Takes the typed text and trims it in place, so no untrimmed copy is left behind.
    pub fn new(text: String) -> Self {
        let mut text = Zeroizing::new(text);
        let end = text.trim_end().len();
        text.truncate(end);
        let start = text.len() - text.trim_start().len();
        text.drain(..start);
        Self(text)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The host's rule (`validateCallbackURL`): not empty, at most 1024 bytes, no control character.
    pub fn is_valid(&self) -> bool {
        (1..=MAX_CALLBACK_URL_BYTES).contains(&self.0.len()) && !self.0.chars().any(char::is_control)
    }
}

impl std::fmt::Debug for CallbackUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CallbackUrl(redacted)")
    }
}

/// Overwrites the address of a request when it is dropped, also when the task that holds it is dropped midway.
struct WipeOnDrop(pb::SubmitSessionMcpOAuthCallbackRequest);

impl Drop for WipeOnDrop {
    fn drop(&mut self) {
        self.0.callback_url.zeroize();
    }
}

impl std::fmt::Debug for pb::SubmitSessionMcpOAuthCallbackRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubmitSessionMcpOAuthCallbackRequest")
            .field("command_id", &self.command_id)
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for pb::AuthenticateSessionMcpResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthenticateSessionMcpResponse").field("callback_expected", &self.callback_expected).finish_non_exhaustive()
    }
}

impl HostClient {
    pub async fn context_usage(&self, session_id: &str) -> Result<ContextUsage, LinkError> {
        let request = pb::GetContextUsageRequest { session_id: session_id.to_owned() };
        Ok(self.unary(&GET_CONTEXT_USAGE_RPC, &request).await?.into())
    }

    pub async fn mcp_status(&self, session_id: &str) -> Result<Vec<McpServer>, LinkError> {
        let request = pb::GetSessionMcpStatusRequest { session_id: session_id.to_owned() };
        Ok(servers(self.unary(&GET_SESSION_MCP_STATUS_RPC, &request).await?.servers))
    }

    pub async fn mcp_reconnect(&self, command_id: &str, session_id: &str, name: &str) -> Result<(), LinkError> {
        let request =
            pb::ReconnectSessionMcpRequest { command_id: command_id.to_owned(), session_id: session_id.to_owned(), name: name.to_owned() };
        self.unary(&RECONNECT_SESSION_MCP_RPC, &request).await.map(drop)
    }

    pub async fn mcp_toggle(&self, command_id: &str, session_id: &str, name: &str, enabled: bool) -> Result<(), LinkError> {
        let request = pb::ToggleSessionMcpRequest {
            command_id: command_id.to_owned(),
            session_id: session_id.to_owned(),
            name: name.to_owned(),
            enabled,
        };
        self.unary(&TOGGLE_SESSION_MCP_RPC, &request).await.map(drop)
    }

    pub async fn mcp_authenticate(&self, command_id: &str, session_id: &str, name: &str) -> Result<McpAuth, LinkError> {
        let request = pb::AuthenticateSessionMcpRequest {
            command_id: command_id.to_owned(),
            session_id: session_id.to_owned(),
            name: name.to_owned(),
        };
        let response = self.unary(&AUTHENTICATE_SESSION_MCP_RPC, &request).await?;
        Ok(McpAuth::new(response.auth_url, response.callback_expected))
    }

    /// Moves the address into the request and overwrites it when the call ends or is dropped.
    pub async fn mcp_submit_callback(&self, command_id: &str, session_id: &str, name: &str, mut url: CallbackUrl) -> Result<(), LinkError> {
        let request = WipeOnDrop(pb::SubmitSessionMcpOAuthCallbackRequest {
            command_id: command_id.to_owned(),
            session_id: session_id.to_owned(),
            name: name.to_owned(),
            callback_url: std::mem::take(&mut *url.0),
        });
        self.unary(&SUBMIT_SESSION_MCP_OAUTH_CALLBACK_RPC, &request.0).await.map(drop)
    }
}

#[cfg(test)]
#[path = "controls_tests.rs"]
mod tests;
