//! One bridge process: check the arguments and the token, attach, serve until the input closes.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use rmcp::service::QuitReason;
use rmcp::transport::io::stdio_pipes;
use rmcp::ServiceExt;

use crate::hangup::Hangup;
use crate::input::End;
use crate::log;
use crate::server::Bridge;
use crate::session::Session;
use crate::token::SessionToken;
use crate::transport;

const EXIT_OK: u8 = 0;
const EXIT_FAILURE: u8 = 1;
const EXIT_USAGE: u8 = 2;
/// Time given to queued replies when the server has ended.
const FLUSH_TIMEOUT: Duration = Duration::from_millis(500);

/// `mcp-bridge --socket <path>`, exactly what the Go binary accepts.
fn socket_argument(args: &[OsString]) -> Option<PathBuf> {
    match args {
        [command, flag, socket] if command == "mcp-bridge" && flag == "--socket" && !socket.is_empty() => Some(PathBuf::from(socket)),
        _ => None,
    }
}

/// Serves MCP on stdin and stdout and returns the exit code. Nothing it logs carries the token.
pub async fn run(args: &[OsString], token: Option<OsString>) -> u8 {
    let Some(socket) = socket_argument(args) else {
        log::error("usage: fugue-mcp-bridge mcp-bridge --socket <path>", "invalid_argument");
        return EXIT_USAGE;
    };
    let Some(token) = SessionToken::from_env(token) else {
        log::error("fugue mcp-bridge needs the session token and the host socket", "permission_denied");
        return EXIT_FAILURE;
    };
    let session = match Session::attach(&socket, &token).await {
        Ok(session) => session,
        Err(err) => {
            log::error("fugue mcp-bridge could not attach to the host", err.code);
            return EXIT_FAILURE;
        }
    };
    let (reader, writer) = stdio_pipes();
    let (transport, input, tasks) = transport::start(reader, writer, Hangup::stdin());
    // Boxed: the handshake future is large.
    let served = match Box::pin(Bridge::new(session, input.clone()).serve(transport)).await {
        Ok(running) => matches!(running.waiting().await, Ok(QuitReason::Closed | QuitReason::Cancelled)),
        // The input ending before `initialize` is a normal stop.
        Err(rmcp::service::ServerInitializeError::ConnectionClosed(_)) => true,
        Err(_) => false,
    };
    tasks.reader.abort();
    // A vendor that stopped reading does not hold the exit.
    let _ = tokio::time::timeout(FLUSH_TIMEOUT, tasks.writer).await;
    let failure = match input.end() {
        End::Oversized => Some(("fugue mcp-bridge stopped: an input line is too long", "resource_exhausted")),
        End::Unwritable => Some(("fugue mcp-bridge stopped: it could not write to the vendor", "unavailable")),
        _ => (!served).then_some(("fugue mcp-bridge stopped", "internal")),
    };
    match failure {
        Some((message, code)) => {
            log::error(message, code);
            EXIT_FAILURE
        }
        None => EXIT_OK,
    }
}
