//! Purpose: `fugue-hostd` daemon binary serving `fugue.host.v1.HostService` over a private Unix socket.
//! Owner: Fugue core maintainers (FUG-567, FUG-568).
//! Callers: End-user CLI / desktop launcher (binary entrypoint only; no crate may depend on `fugue-hostd`).

mod config;
mod discovery;
mod errors;
mod events;
mod hooks;
mod host_topic;
mod log;
mod services;
mod state;
mod stop;

use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::errcode::Error;
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_rpc::{current_euid, verify_private_dir, BoundUnixServer, RpcRouter, ShutdownHandle, UnixServerBuilder};
use fugue_secretstore::{SecretService, SecretStore};
use fugue_storage::Store;
use fugue_vault::{SqlKeyringStore, Vault};
use fugue_vendorstore::VendorStore;

use config::{parse_abs_path, Config, LogLevel};
use discovery::{remove_host_file, write_host_file, HostFile};
use events::EventHub;
use hooks::HostHooks;
use log::HostLogger;
use services::appstate::{self, AppState};
use services::snapshots;
use services::workspace::{self, WorkspaceHost};
use services::{accounts, host, interaction, memory, secrets, transcript, vault as vault_service, vendor, Core};
use state::HostState;
use stop::{abandon, close_store, watch_stop, STOP_DEADLINE};

/// The host serves a handful of local clients; more threads would only raise what a flood of
/// requests can make it hold at once.
const WORKER_THREADS: usize = 4;
/// A request is a few short fields, and `Hello` is read before any lease. A service whose requests
/// are larger raises it for its own methods.
const REQUEST_MAX_BYTES: usize = 64 * 1024;
/// How long the vault and the store may take to finish what is in flight at shutdown.
const CLOSE_DEADLINE: Duration = Duration::from_secs(5);

/// How long the exit waits for a blocking task still running, such as an image fetch.
const BLOCKING_GRACE: Duration = Duration::from_millis(500);

/// Runs `host` to its end, then stops the runtime. Dropping a runtime instead would wait for its
/// blocking tasks, which by then have nobody to answer.
fn run_to_exit<T>(runtime: tokio::runtime::Runtime, host: impl Future<Output = T>) -> T {
    let outcome = runtime.block_on(host);
    runtime.shutdown_timeout(BLOCKING_GRACE);
    outcome
}

/// Writes one line to stderr. A closed stderr is ignored: `eprintln!` would panic.
fn report(message: impl std::fmt::Display) {
    let _ = writeln!(std::io::stderr(), "fugue-hostd: {message}");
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

async fn open_transcripts(
    store: &Arc<Store>,
    vault: &Vault,
    hub: &Arc<EventHub>,
    logger: &Arc<HostLogger>,
) -> Result<(Arc<transcript::Transcripts>, Arc<transcript::Protected>), String> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let records = VendorStore::new(Arc::clone(store), vault.clone(), Arc::clone(&clock), Arc::new(OsRandom), Default::default())
        .map_err(|e| format!("open the vendor store: {e}"))?;
    let ids = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let mask = Arc::new(transcript::Protected::new(SecretStore::new(Arc::clone(store), vault.clone(), Arc::clone(&clock), ids)));
    let ports = transcript::Ports {
        store: records,
        vault: vault.clone(),
        mask: Arc::clone(&mask) as Arc<dyn transcript::Masker>,
        clock,
        hub: Arc::clone(hub),
        logger: Arc::clone(logger),
    };
    let transcripts = transcript::Transcripts::open(ports).await.map_err(|e| format!("open the transcripts: {e}"))?;
    Ok((transcripts, mask))
}

fn open_approvals(
    store: &Arc<Store>,
    vault: &Vault,
    hub: &Arc<EventHub>,
    logger: &Arc<HostLogger>,
    secrets: &Arc<SecretService>,
    redactor: Arc<transcript::Protected>,
) -> Result<Arc<interaction::Approvals>, String> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let ports = interaction::Ports {
        hub: Arc::clone(hub),
        logger: Arc::clone(logger),
        vault: vault.clone(),
        secrets: Arc::clone(secrets),
        values: SecretStore::new(Arc::clone(store), vault.clone(), Arc::clone(&clock), Arc::clone(&ids)),
        redactor,
        clock,
        ids,
    };
    interaction::Approvals::open(ports).map_err(|e| format!("open the approvals: {e}"))
}

/// Where this run of the host is configured and lives.
struct Places<'a> {
    cfg: &'a Config,
    data_dir: &'a Path,
    socket_path: &'a Path,
}

fn runtime_dir(cfg: &Config) -> Result<PathBuf, String> {
    cfg.runtime_dir
        .clone()
        .or_else(|| current_euid().ok().map(|uid| std::env::temp_dir().join(format!("fugue-{uid}"))))
        .ok_or_else(|| "cannot determine the runtime directory".to_string())
}

/// The workspace service. It fails on a directory or a global configuration that cannot be used,
/// as the Go host does.
fn open_workspaces(
    places: Places<'_>,
    store: &Arc<Store>,
    hub: &Arc<EventHub>,
    state: &Arc<HostState>,
    logger: &Arc<HostLogger>,
    approvals: &Arc<interaction::Approvals>,
) -> Result<Arc<WorkspaceHost>, String> {
    let Places { cfg, data_dir, socket_path } = places;
    let user_home = parse_abs_path("HOME", std::env::var("HOME").ok())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "cannot determine the home directory; set HOME".to_string())?;
    let runtime_dir = runtime_dir(cfg)?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let setup = workspace::Setup {
        fugue_home: std::env::var("SYNX_FUGUE_HOME").ok(),
        user_home,
        data_dir: data_dir.to_owned(),
        private_dirs: cfg.private_dirs(socket_path, &runtime_dir),
        runtime_dir,
        clock,
        ids,
        wait: workspace::WAIT,
        probe: Arc::new(|_| {}),
        policy_changed: interaction::policy_hook(approvals),
    };
    let reports = Arc::clone(logger);
    let report = move |task: &'static str, err: &Error| reports.log(LogLevel::Warn, &format!("{task}: {err}"));
    WorkspaceHost::open(setup, Arc::clone(store), Arc::clone(hub), Arc::clone(state), report)
        .map_err(|e| format!("open the workspaces: {e}"))
}

async fn run_daemon(cfg: Config) -> Result<u8, String> {
    let data_dir = match cfg.data_dir.clone() {
        Some(dir) => dir,
        None => default_data_dir()?,
    };
    let euid = current_euid().map_err(|e| format!("determine effective uid: {e}"))?;
    verify_private_dir(&data_dir, euid, true).map_err(|e| format!("verify data directory: {e}"))?;
    // Locks the data directory until the process is gone or the store is closed.
    let ids = UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom));
    let store = Arc::new(Store::open(&data_dir, &SystemClock, &ids).map_err(|e| e.to_string())?);
    let vault = Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &ids, Arc::new(OsRandom), Arc::new(SystemClock))
        .map_err(|e| format!("open the vault: {e}"))?;
    let logger = Arc::new(HostLogger::open(&data_dir, euid, cfg.log_level).map_err(|e| format!("open host log: {e}"))?);
    let socket_path = cfg.resolve_socket_path(&data_dir).map_err(|e| e.to_string())?;
    let server_cfg = UnixServerBuilder::new().socket_path(&socket_path).build().map_err(|e| format!("socket config: {e}"))?;
    let bound = BoundUnixServer::bind(server_cfg).map_err(|e| format!("bind socket: {e}"))?;

    let (shutdown_handle, shutdown_rx) = ShutdownHandle::new();
    let hub = EventHub::new(store.incarnation().incarnation_id.clone());
    vault_service::register_topic(&hub, &vault).map_err(|e| format!("register the vault topic: {e}"))?;
    let state = HostState::new(shutdown_handle.clone(), Arc::clone(&hub));
    host_topic::register(&hub, &state).map_err(|e| format!("register the host topics: {e}"))?;
    // Before host.json: a host that cannot serve the transcripts never announces itself.
    let (transcripts, redactor) = open_transcripts(&store, &vault, &hub, &logger).await?;
    let secrets = secrets::open(&store, &vault, &hub, &logger, transcripts.mask()).map_err(|e| format!("open the secrets: {e}"))?;
    let approvals = open_approvals(&store, &vault, &hub, &logger, &secrets, redactor)?;
    let env: Vec<_> = std::env::vars_os().collect();
    let ports = accounts::Ports {
        state: Arc::clone(&state),
        hub: Arc::clone(&hub),
        logger: Arc::clone(&logger),
        redactor: transcripts.mask(),
        env: env.clone(),
    };
    let accounts = accounts::open(ports).map_err(|e| format!("open the vendor accounts: {e}"))?;
    let snapshots = snapshots::for_host(&cfg, &data_dir, &socket_path, &runtime_dir(&cfg)?, &logger).await?;
    let workspaces =
        open_workspaces(Places { cfg: &cfg, data_dir: &data_dir, socket_path: &socket_path }, &store, &hub, &state, &logger, &approvals)?;
    let held = Arc::clone(&snapshots);
    workspaces.serve_baselines(Arc::new(move |session, path| held.baseline(session, path)));
    let app_state = AppState::open(Arc::clone(&store), Arc::clone(&hub), Arc::new(SystemClock))
        .map_err(|e| format!("register the app state topic: {e}"))?;
    let vendors = vendor::open(vendor::Host {
        data_dir: &data_dir,
        crash_point: cfg.crash_point.clone(),
        store: &store,
        vault: &vault,
        transcripts: &transcripts,
        hub: &hub,
        logger: &logger,
        processes: accounts.processes().clone(),
        accounts: accounts.registry(),
        snapshots: Arc::clone(&snapshots) as _,
        approvals: &approvals,
        env,
    })
    .await?;
    let memory =
        memory::open(&store, Arc::clone(&workspaces), &hub, &logger).await.map_err(|e| format!("open the workspace memory: {e}"))?;
    let hf = HostFile {
        pid: std::process::id(),
        started_at: state.started_at_rfc3339.clone(),
        socket_path: socket_path.to_string_lossy().into_owned(),
        api_versions: state.supported_api_versions.clone(),
        host_version: state.host_version.clone(),
    };
    // Before host.json announces the host, so a signal sent on seeing it is caught.
    let stop_code = watch_stop(Arc::clone(&state), Arc::clone(&logger), STOP_DEADLINE).map_err(|e| format!("watch stop signals: {e}"))?;
    write_host_file(&data_dir, &hf).map_err(|e| format!("write host.json: {e}"))?;
    logger.log(LogLevel::Info, "fugue-hostd started");

    let core = Arc::new(Core {
        state: Arc::clone(&state),
        logger: Arc::clone(&logger),
        hub,
        store,
        vault,
        transcripts,
        secrets,
        accounts,
        workspaces,
        vendors,
        approvals,
        memory,
    });
    let router = RpcRouter::new().with_default_message_limit(REQUEST_MAX_BYTES);
    let router = host::routes(router, &core);
    let router = vault_service::routes(router, &core);
    let router = transcript::routes(router, &core, &core.transcripts);
    let router = secrets::routes(router, &core).map_err(|e| format!("route the secrets: {e}"))?;
    let router = accounts::routes(router, &core);
    let router = workspace::routes(router, &core, &core.workspaces).map_err(|e| format!("route the workspaces: {e}"))?;
    let router = appstate::routes(router, &core, &app_state).map_err(|e| format!("route the app state: {e}"))?;
    let router = vendor::routes(router, &core, &core.vendors).map_err(|e| format!("route the vendor sessions: {e}"))?;
    let router = interaction::routes(router, &core).map_err(|e| format!("route the approvals: {e}"))?;
    let router = memory::routes(router, &core).map_err(|e| format!("route the workspace memory: {e}"))?;
    let closed = Arc::clone(&core.workspaces);
    let hooks = Arc::new(HostHooks::new(Arc::clone(&state), Arc::clone(&logger)).on_closed(move |id| closed.connection_closed(id)));
    // The vendors stop as the drain starts: a request that waits for one ends with it.
    let (vendors, mut draining) = (Arc::clone(&core.vendors), state.stream_end_rx());
    tokio::spawn(async move {
        if draining.wait_for(|draining| *draining).await.is_ok() {
            vendors.close(vendor::STOP_LIMIT).await;
        }
    });
    let serve_res = bound.serve(router, shutdown_rx, hooks).await;

    let _ = remove_host_file(&data_dir);
    // Before anything that ends the process: no vendor outlives the host. Their last events are
    // also sealed and published by what closes below.
    core.vendors.close(vendor::STOP_LIMIT).await;
    if let Err(err) = &serve_res {
        // A handler may still be writing: exit with the directory lock held, so the next host
        // cannot take it before this process and its threads are gone.
        abandon(&state, &logger, &format!("serve failed: {err}"));
    }
    // After the sessions: the end of their turns used it.
    if let Err(err) = snapshots.close(CLOSE_DEADLINE).await {
        logger.log(LogLevel::Warn, &format!("close the turn snapshots: {err}"));
    }
    // The logins and checks first: they have processes to stop. Then what writes through the store.
    if let Err(err) = core.accounts.close(CLOSE_DEADLINE).await {
        logger.log(LogLevel::Warn, &format!("close the vendor accounts: {err}"));
    }
    if let Err(err) = core.secrets.close(CLOSE_DEADLINE).await {
        logger.log(LogLevel::Warn, &format!("close the secrets: {err}"));
    }
    let workspaces = core.workspaces.close(CLOSE_DEADLINE).await;
    // The vendor store first: it seals through the vault. Then the vault, which reads through the store.
    if let Err(err) = core.transcripts.close(CLOSE_DEADLINE).await {
        logger.log(LogLevel::Warn, &format!("close the transcripts: {err}"));
    }
    if let Err(err) = core.vault.shutdown(CLOSE_DEADLINE).await {
        logger.log(LogLevel::Warn, &format!("close the vault: {err}"));
    }
    close_store(&core.store, workspaces, CLOSE_DEADLINE, |why| abandon(&state, &logger, why)).await;
    logger.log(LogLevel::Info, "fugue-hostd stopped");
    Ok(stop_code.load(Ordering::Acquire))
}

fn main() -> ExitCode {
    fugue_platform::panics::install();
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
    match run_to_exit(runtime, run_daemon(config)) {
        Ok(code) => ExitCode::from(code),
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

    #[test]
    fn a_host_that_cannot_open_the_transcripts_is_never_announced() {
        use std::os::unix::fs::DirBuilderExt;
        let dir = std::env::temp_dir().join(format!("fugue-hostd-unannounced-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let runtime = build_runtime().unwrap();
        runtime.block_on(async {
            let ids = UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom));
            let store = Store::open(&dir, &SystemClock, &ids).unwrap();
            store
                .call(|conn| {
                    conn.execute("ALTER TABLE vendor_sessions RENAME TO vendor_sessions_gone", [])
                        .map_err(|err| fugue_storage::db_error("break the sessions table", err))
                })
                .await
                .unwrap();
            store.close(CLOSE_DEADLINE).await.unwrap();
        });
        let data_dir = dir.to_str().unwrap().to_owned();
        let cfg = Config::from_env(|key| (key == config::ENV_DATA_DIR).then(|| data_dir.clone())).unwrap();

        let refused = runtime.block_on(run_daemon(cfg)).unwrap_err();

        assert!(refused.contains("open the transcripts"), "{refused}");
        assert!(!dir.join("host.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_exit_does_not_wait_for_a_blocking_task() {
        let (release, blocked) = std::sync::mpsc::channel::<()>();
        let (ended, end) = std::sync::mpsc::channel();
        run_to_exit(build_runtime().unwrap(), async move {
            let (entered, running) = tokio::sync::oneshot::channel();
            tokio::task::spawn_blocking(move || {
                let _ = entered.send(());
                // Held until the test releases it; the bound only ends a run that waits for it.
                let released = blocked.recv_timeout(Duration::from_secs(30)).is_ok();
                let _ = ended.send(released);
            });
            running.await.unwrap();
        });
        release.send(()).unwrap();
        assert!(end.recv().unwrap(), "the exit waited for the blocking task");
    }
}
