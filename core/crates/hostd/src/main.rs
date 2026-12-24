//! Purpose: `fugue-hostd` daemon binary serving `fugue.host.v1.HostService` over a private Unix socket.
//! Owner: Fugue core maintainers (FUG-567, FUG-568).
//! Callers: End-user CLI / desktop launcher (binary entrypoint only; no crate may depend on `fugue-hostd`).

mod config;
mod discovery;
mod hooks;
mod lock;
mod log;
mod service;
mod state;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use tokio::signal::unix::{signal, SignalKind};

use fugue_rpc::{current_euid, verify_private_dir, BoundUnixServer, ShutdownHandle, UnixServerBuilder};

use config::{parse_abs_path, Config, LogLevel};
use discovery::{remove_host_file, write_host_file, HostFile};
use hooks::HostHooks;
use lock::DirLock;
use log::HostLogger;
use service::build_host_router;
use state::HostState;

/// The host serves a handful of local clients; more threads would only raise what a flood of
/// requests can make it hold at once.
const WORKER_THREADS: usize = 4;
/// 128 + SIGINT, the Go host's `exitInterrupted`.
const EXIT_INTERRUPTED: i32 = 130;

/// Writes one line to stderr. A closed or full stderr is ignored: `eprintln!` would panic, and
/// unwinding would release the directory lock under a handler that still runs.
fn report(message: impl std::fmt::Display) {
    let _ = writeln!(std::io::stderr(), "fugue-hostd: {message}");
}

/// Ends the process without unwinding, so what it holds is released only when it is gone.
fn abandon(message: impl std::fmt::Display) -> ! {
    report(message);
    std::process::exit(1)
}

fn build_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread().worker_threads(WORKER_THREADS).enable_all().build()
}

fn default_data_dir() -> Result<PathBuf, String> {
    if let Some(xdg) = parse_abs_path("XDG_CONFIG_HOME", std::env::var("XDG_CONFIG_HOME").ok()).map_err(|e| e.to_string())? {
        return Ok(xdg.join("Fugue"));
    }
    if let Some(home) = parse_abs_path("HOME", std::env::var("HOME").ok()).map_err(|e| e.to_string())? {
        #[cfg(target_os = "macos")]
        {
            return Ok(home.join("Library/Application Support/Fugue"));
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Ok(home.join(".config/Fugue"));
        }
    }
    Err("cannot determine data directory; set SYNX_FUGUE_DATA_DIR".to_string())
}

async fn run_daemon(cfg: Config) -> Result<(), String> {
    let data_dir = match cfg.data_dir.clone() {
        Some(dir) => dir,
        None => default_data_dir()?,
    };
    let euid = current_euid().map_err(|e| format!("determine effective uid: {e}"))?;
    verify_private_dir(&data_dir, euid, true).map_err(|e| format!("verify data directory: {e}"))?;
    let _lock = DirLock::acquire(&data_dir, euid).map_err(|e| e.to_string())?;
    let logger = Arc::new(HostLogger::open(&data_dir, euid, cfg.log_level).map_err(|e| format!("open host log: {e}"))?);
    let socket_path = cfg.resolve_socket_path(&data_dir).map_err(|e| e.to_string())?;
    let server_cfg = UnixServerBuilder::new().socket_path(&socket_path).build().map_err(|e| format!("socket config: {e}"))?;
    let bound = BoundUnixServer::bind(server_cfg).map_err(|e| format!("bind socket: {e}"))?;

    let (shutdown_handle, shutdown_rx) = ShutdownHandle::new();
    let state = HostState::new(shutdown_handle.clone());
    let hf = HostFile {
        pid: std::process::id(),
        started_at: state.started_at_rfc3339.clone(),
        socket_path: socket_path.to_string_lossy().into_owned(),
        api_versions: state.supported_api_versions.clone(),
        host_version: state.host_version.clone(),
    };
    // Before host.json announces the host, so a signal sent on seeing it is caught.
    install_signal_handlers(Arc::clone(&state), Arc::clone(&logger)).map_err(|e| format!("install signal handlers: {e}"))?;
    write_host_file(&data_dir, &hf).map_err(|e| format!("write host.json: {e}"))?;
    logger.log(LogLevel::Info, "fugue-hostd started");

    let router = build_host_router(Arc::clone(&state), Arc::clone(&logger));
    let hooks = Arc::new(HostHooks::new(Arc::clone(&state), Arc::clone(&logger)));
    let serve_res = bound.serve(router, shutdown_rx, hooks).await;

    let _ = remove_host_file(&data_dir);
    if let Err(err) = &serve_res {
        // A handler may still be writing: exit with the directory lock held, so the next host
        // cannot take it before this process and its threads are gone.
        logger.log(LogLevel::Error, "fugue-hostd stopped with a request handler still running");
        abandon(format_args!("serve failed: {err}"));
    }
    logger.log(LogLevel::Info, "fugue-hostd stopped");
    Ok(())
}

/// SIGINT or SIGTERM drains; a second one ends the wait with the exit code the Go host gives that
/// signal (`cmd/fugue/serve.go`). The process exits with the directory lock held, and leaves the
/// socket and `host.json` for the next start to replace.
fn install_signal_handlers(state: Arc<HostState>, logger: Arc<HostLogger>) -> std::io::Result<()> {
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    tokio::spawn(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = term.recv() => {}
        }
        state.trigger_shutdown(false);
        let code = tokio::select! {
            _ = interrupt.recv() => EXIT_INTERRUPTED,
            _ = term.recv() => 0,
        };
        logger.log(LogLevel::Warn, "second stop signal; ending the drain wait");
        std::process::exit(code);
    });
    Ok(())
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        let _ = writeln!(std::io::stdout(), "fugue-hostd {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let config = match Config::from_env(|key| std::env::var(key).ok()) {
        Ok(cfg) => cfg,
        Err(err) => {
            report(err);
            return ExitCode::FAILURE;
        }
    };
    let runtime = match build_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            report(format_args!("failed to start runtime: {err}"));
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run_daemon(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            report(err);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_has_a_fixed_number_of_workers() {
        assert_eq!(build_runtime().unwrap().metrics().num_workers(), WORKER_THREADS);
    }

    /// The test binary runs itself: the child gives up with a stderr nobody reads and must still
    /// exit 1, where `eprintln!` would panic and unwind.
    #[test]
    fn abandoning_with_a_closed_stderr_exits_without_unwinding() {
        const CHILD: &str = "FUGUE_TEST_ABANDON";
        if std::env::var_os(CHILD).is_some() {
            // The parent closes its end first.
            let mut wait = String::new();
            let _ = std::io::stdin().read_line(&mut wait);
            abandon("serve failed");
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["abandoning_with_a_closed_stderr", "--nocapture"])
            .env(CHILD, "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stderr.take());
        drop(child.stdin.take());
        assert_eq!(child.wait().unwrap().code(), Some(1));
    }
}
