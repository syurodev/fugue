//! Purpose: `fugue-hostd` daemon binary serving `fugue.host.v1.HostService` over a private Unix socket.
//! Owner: Fugue core maintainers (FUG-567, FUG-568).
//! Callers: End-user CLI / desktop launcher (binary entrypoint only; no crate may depend on `fugue-hostd`).

mod config;
mod discovery;
mod lock;
mod log;
mod service;
mod state;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use fugue_rpc::{current_euid, verify_private_dir, BoundUnixServer, ShutdownHandle, UnixServerBuilder};

use config::{parse_abs_path, Config, LogLevel};
use discovery::{remove_host_file, write_host_file, HostFile};
use lock::DirLock;
use log::HostLogger;
use service::build_host_router;
use state::HostState;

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
    write_host_file(&data_dir, &hf).map_err(|e| format!("write host.json: {e}"))?;
    logger.log(LogLevel::Info, "fugue-hostd started");

    install_signal_handlers(Arc::clone(&state));
    let router = build_host_router(Arc::clone(&state), Arc::clone(&logger));
    let on_closed_state = Arc::clone(&state);
    let serve_res = bound.serve(router, shutdown_rx, move |conn_id| on_closed_state.release_conn(conn_id)).await;

    let _ = remove_host_file(&data_dir);
    logger.log(LogLevel::Info, "fugue-hostd stopped");
    serve_res.map_err(|e| format!("serve failed: {e}"))
}

fn install_signal_handlers(state: Arc<HostState>) {
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            let mut term = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(s) => s,
                Err(_) => return,
            };
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            state.trigger_shutdown(false);
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
            state.trigger_shutdown(false);
        }
    });
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("fugue-hostd {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let config = match Config::from_env(|key| std::env::var(key).ok()) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("fugue-hostd: {err}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("fugue-hostd: failed to start runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run_daemon(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("fugue-hostd: {err}");
            ExitCode::FAILURE
        }
    }
}
