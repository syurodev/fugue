//! Purpose: The MCP stdio server a vendor session runs: it proxies Fugue tools to the host's session tool
//! service and holds no authority of its own (host-api §7). The only crate that depends on `rmcp`.
//! Owner: Fugue core maintainers (FUG-567, FUG-569).
//! Callers: the `fugue-mcp-bridge` binary.
//!
//! Invocation: `fugue-mcp-bridge mcp-bridge --socket <path>`, the argument list of `fugue mcp-bridge`, so
//! a host switches a vendor's MCP configuration by changing only the command path. The session token
//! comes from `FUGUE_SESSION_TOKEN`; without it, or without the socket, the process exits with a failure.

mod hangup;
mod input;
mod log;
mod message;
mod run;
mod server;
mod session;
mod token;
mod transport;

pub use input::MAX_LINE_BYTES;
pub use run::run;
pub use transport::MAX_UNANSWERED;
