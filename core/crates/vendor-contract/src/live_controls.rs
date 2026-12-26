//! The live controls of a running session and what an adapter says it offers.

use fugue_platform::errcode::Error;
use fugue_platform::redact::Secret;
use futures::future::BoxFuture;

use crate::{ContextUsage, InterruptReceipt, McpAuth, McpServerStatus, TurnRef};

/// The changes and readings a session takes while it runs. A session offers those its adapter's
/// capability names. Every value is checked by the implementation before anything is sent, a
/// change counts only on the vendor's success answer, and no error quotes the vendor.
pub trait Controls: Send + Sync {
    /// Switches the permission mode; [`crate::Session::permission_mode`] then reports the mode
    /// the vendor says is in effect.
    fn set_permission_mode<'a>(&'a self, mode: &'a str) -> BoxFuture<'a, Result<(), Error>>;
    /// Switches the model; the empty one is the account default.
    fn set_model<'a>(&'a self, model: &'a str) -> BoxFuture<'a, Result<(), Error>>;
    /// Changes the reasoning effort, empty for the default, and returns the level to record.
    fn set_effort<'a>(&'a self, effort: &'a str) -> BoxFuture<'a, Result<String, Error>>;
    /// What fills the context window.
    fn context_usage(&self) -> BoxFuture<'_, Result<ContextUsage, Error>>;
    /// The MCP servers of the session.
    fn mcp_status(&self) -> BoxFuture<'_, Result<Vec<McpServerStatus>, Error>>;
    /// Connects a server again.
    fn mcp_reconnect<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>>;
    /// Turns a server on or off.
    fn mcp_toggle<'a>(&'a self, name: &'a str, enabled: bool) -> BoxFuture<'a, Result<(), Error>>;
    /// Starts the OAuth login of a server. The URL is untrusted.
    fn mcp_authenticate<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<McpAuth, Error>>;
    /// Hands the vendor a pasted callback URL, which carries the authorization code.
    fn mcp_submit_callback_url<'a>(&'a self, name: &'a str, callback_url: &'a Secret<String>) -> BoxFuture<'a, Result<(), Error>>;
    /// Stops one background task.
    fn stop_task<'a>(&'a self, task_id: &'a str) -> BoxFuture<'a, Result<(), Error>>;
    /// Detaches the blocking task of a tool call; `true` when the vendor did.
    fn background_task<'a>(&'a self, tool_use_id: &'a str) -> BoxFuture<'a, Result<bool, Error>>;
    /// Stops `turn` and withdraws the messages queued behind it.
    fn cancel_queued<'a>(&'a self, turn: &'a TurnRef) -> BoxFuture<'a, Result<InterruptReceipt, Error>>;
}
