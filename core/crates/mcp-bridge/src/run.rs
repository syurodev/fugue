//! One bridge process: check the arguments and the token, attach, serve until the input closes.

use std::ffi::OsString;
use std::path::PathBuf;

use rmcp::service::QuitReason;
use rmcp::transport::io::stdio_pipes;
use rmcp::ServiceExt;

use crate::input::GuardedInput;
use crate::log;
use crate::server::Bridge;
use crate::session::Session;
use crate::token::SessionToken;

const EXIT_OK: u8 = 0;
const EXIT_FAILURE: u8 = 1;
const EXIT_USAGE: u8 = 2;
/// Input held between the vendor's pipe and the server.
const PUMP_BYTES: usize = 64 << 10;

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
    let (mut guarded, input) = GuardedInput::new(reader);
    // Read on a task of its own: the server does not read while it answers `initialize`, and the end of
    // the input has to be seen then too. A failed read drops `feed`, which ends the server's input.
    let (vendor, mut feed) = tokio::io::duplex(PUMP_BYTES);
    let pump = tokio::spawn(async move { tokio::io::copy(&mut guarded, &mut feed).await });
    // Boxed: the handshake future is large.
    let served = match Box::pin(Bridge::new(session, input.clone()).serve((vendor, writer))).await {
        Ok(running) => matches!(running.waiting().await, Ok(QuitReason::Closed | QuitReason::Cancelled)),
        // The input ending before `initialize` is a normal stop.
        Err(rmcp::service::ServerInitializeError::ConnectionClosed(_)) => true,
        Err(_) => false,
    };
    pump.abort();
    if input.oversized() {
        log::error("fugue mcp-bridge stopped: an input line is too long", "resource_exhausted");
        return EXIT_FAILURE;
    }
    if served {
        EXIT_OK
    } else {
        log::error("fugue mcp-bridge stopped", "internal");
        EXIT_FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Option<PathBuf> {
        socket_argument(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn the_argument_contract_is_that_of_the_go_bridge() {
        assert_eq!(parse(&["mcp-bridge", "--socket", "/run/fugue.sock"]), Some(PathBuf::from("/run/fugue.sock")));
        for args in
            [&["mcp-bridge"][..], &["mcp-bridge", "--socket"], &["mcp-bridge", "--socket", ""], &["mcp-bridge", "--token", "x"], &["serve"]]
        {
            assert_eq!(parse(args), None, "{args:?}");
        }
    }
}
