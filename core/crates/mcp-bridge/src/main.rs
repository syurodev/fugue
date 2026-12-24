//! Purpose: Entry point of the Fugue MCP stdio bridge.
//! Owner: Fugue core maintainers (FUG-569).
//! Callers: vendor CLIs, through the MCP configuration the host writes.

use std::process::ExitCode;
use std::time::Duration;

/// Time left for runtime threads to end; a blocking read of a non-pipe stdin cannot be cancelled.
const RUNTIME_SHUTDOWN: Duration = Duration::from_millis(100);

fn main() -> ExitCode {
    fugue_platform::panics::install();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return ExitCode::FAILURE;
    };
    let code = runtime.block_on(fugue_mcp_bridge::run(&args, std::env::var_os("FUGUE_SESSION_TOKEN")));
    runtime.shutdown_timeout(RUNTIME_SHUTDOWN);
    ExitCode::from(code)
}
