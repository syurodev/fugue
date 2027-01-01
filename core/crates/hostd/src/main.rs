//! Purpose: `fugue-hostd` daemon binary serving `fugue.host.v1.HostService` over a private Unix socket.
//! Owner: Fugue core maintainers (FUG-567, FUG-568).
//! Callers: End-user CLI / desktop launcher (binary entrypoint only; no crate may depend on `fugue-hostd`).

mod bind;
mod cli;
mod config;
mod discovery;
mod errors;
mod events;
mod hooks;
mod host_topic;
mod idle;
mod log;
mod log_file;
mod open_files;
mod orphans;
mod services;
mod state;
mod stop;

use std::future::Future;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::errcode::Error;
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_rpc::{current_euid, verify_private_dir, ShutdownHandle};
use fugue_secretstore::{SecretService, SecretStore};
use fugue_storage::Store;
use fugue_vault::{SqlKeyringStore, Vault};
use fugue_vendorstore::VendorStore;
use tokio_util::task::TaskTracker;

use cli::Command;
use config::{default_data_dir, parse_abs_path, Config, LogLevel};
use discovery::{remove_host_file_of, write_host_file, HostFile};
use events::EventHub;
use hooks::HostHooks;
use log::HostLogger;
use services::appstate::AppState;
use services::snapshots;
use services::workspace::{self, WorkspaceHost};
use services::{accounts, database, interaction, memory, secrets, ssh, transcript, vault as vault_service, vendor, Core};
use state::{HostState, HOST_VERSION};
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

/// The workspace service. It fails on a directory or a global configuration that cannot be used,
/// as the Go host does.
fn open_workspaces(
    places: Places<'_>,
    user_home: std::path::PathBuf,
    store: &Arc<Store>,
    hub: &Arc<EventHub>,
    state: &Arc<HostState>,
    logger: &Arc<HostLogger>,
    approvals: &Arc<interaction::Approvals>,
) -> Result<Arc<WorkspaceHost>, String> {
    let Places { cfg, data_dir, socket_path } = places;
    let runtime_dir = cfg.runtime_dir_or_temp()?;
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

async fn run_daemon(cfg: Config, app_idle_grace: bool) -> Result<u8, String> {
    let data_dir = match cfg.data_dir.clone() {
        Some(dir) => dir,
        None => default_data_dir()?,
    };
    let euid = current_euid().map_err(|e| format!("determine effective uid: {e}"))?;
    verify_private_dir(&data_dir, euid, true).map_err(|e| format!("verify data directory: {e}"))?;
    // Locks the data directory until the process is gone or the store is closed.
    let ids = UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom));
    let logger = Arc::new(HostLogger::for_host(cfg.log_level, &data_dir, euid));
    open_files::log(&logger);
    // A copy of the database can take minutes: the log says that the host waits for it.
    let store = match Store::open_saying(&data_dir, &SystemClock, &ids, &|line| logger.log(LogLevel::Info, line)) {
        Ok(store) => Arc::new(store),
        Err(err) => {
            report(&err);
            return Ok(cli::startup_exit_code(&err));
        }
    };
    // Declared after the store: however the daemon ends, this runs while the data directory is held.
    let left = orphans::at_end(Arc::clone(&logger), fugue_process::kill_adopted);
    let vault = Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &ids, Arc::new(OsRandom), Arc::new(SystemClock))
        .map_err(|e| format!("open the vault: {e}"))?;
    let socket_path = cfg.resolve_socket_path(&data_dir).map_err(|e| e.to_string())?;
    let socket = bind::bind_socket(&socket_path).await?;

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
    let user_home = parse_abs_path("HOME", std::env::var_os("HOME"))
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "cannot determine the home directory; set HOME".to_string())?;
    let ssh = ssh::open(ssh::Ports::host(&store, &vault, &hub, &logger, transcripts.mask(), &env)).map_err(|e| format!("open ssh: {e}"))?;
    let database = database::open(&store, &vault, &logger, transcripts.mask(), Arc::clone(&ssh), user_home.clone());
    let ports = accounts::Ports {
        state: Arc::clone(&state),
        hub: Arc::clone(&hub),
        logger: Arc::clone(&logger),
        redactor: transcripts.mask(),
        env: env.clone(),
    };
    let accounts = accounts::open(ports).map_err(|e| format!("open the vendor accounts: {e}"))?;
    let snapshots = snapshots::for_host(&cfg, &data_dir, &socket_path, &logger, &state).await?;
    let places = Places { cfg: &cfg, data_dir: &data_dir, socket_path: &socket_path };
    let workspaces = open_workspaces(places, user_home, &store, &hub, &state, &logger, &approvals)?;
    snapshots.serve_baselines(&workspaces);
    snapshots.serve_marks(&workspaces, Arc::clone(&transcripts), vault.clone());
    workspaces.serve_named(Arc::clone(&transcripts));
    let app_state = AppState::open(Arc::clone(&store), Arc::clone(&hub), Arc::new(SystemClock))
        .map_err(|e| format!("register the app state topic: {e}"))?;
    let vendors = vendor::open(vendor::Host {
        workspaces: &workspaces,
        crash_point: cfg.crash_point.clone(),
        vault: &vault,
        transcripts: &transcripts,
        hub: &hub,
        logger: &logger,
        processes: accounts.processes().clone(),
        accounts: accounts.registry(),
        data_dir: data_dir.clone(),
        snapshots: Arc::clone(&snapshots) as _,
        listing_dir: data_dir.join("vendor-listing"),
        approvals: &approvals,
        socket: &socket_path,
        env: env.clone(),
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
    let bound = socket.reachable().await?;
    write_host_file(&data_dir, &hf).map_err(|e| format!("write host.json: {e}"))?;
    // Gone before the socket is, as the Go host does it: a client that finds neither takes the
    // host as stopped on purpose, not as dead. The directory lock stays to the end.
    let (announced, warned) = (data_dir.clone(), Arc::clone(&logger));
    state.on_drain(move || {
        if let Err(err) = remove_host_file_of(&announced, std::process::id()) {
            warned.log(LogLevel::Warn, &format!("remove host.json: {err}"));
        }
    });
    logger.log(LogLevel::Info, "fugue-hostd started");
    if app_idle_grace {
        let (state, logger, at_work) = (Arc::clone(&state), Arc::clone(&logger), snapshots.at_work());
        tokio::spawn(async move {
            if idle::stop_when_unused(state, idle::APP_IDLE_GRACE, at_work).await {
                logger.log(LogLevel::Info, "no client left; the host drains");
            }
        });
    }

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
        database,
        ssh,
        ui: Default::default(),
        work_items: TaskTracker::new(),
    });
    let (router, work_items) = services::router(&core, &app_state, &env)?;
    database::keep_retention(&core.database, &core.vault, &logger, state.stream_end_rx());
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

    // Before anything that ends the process: no vendor outlives the host. Their last events are
    // also sealed and published by what closes below.
    core.vendors.close(vendor::STOP_LIMIT).await;
    if let Err(err) = &serve_res {
        // A handler may still be writing: exit with the directory lock held, so the next host
        // cannot take it before this process and its threads are gone.
        abandon(&state, &logger, &format!("serve failed: {err}"));
    }
    // After the sessions: what they said last is still looked at, and `gh` stops.
    work_items.close(CLOSE_DEADLINE).await;
    // After the sessions: the end of their turns used it.
    snapshots.close(CLOSE_DEADLINE).await;
    // The logins and checks first: they have processes to stop. Then what writes through the store.
    if let Err(err) = core.accounts.close(CLOSE_DEADLINE).await {
        logger.log(LogLevel::Warn, &format!("close the vendor accounts: {err}"));
    }
    // A create a client gave up on goes on by itself, and writes through the store.
    core.work_items.close();
    if tokio::time::timeout(CLOSE_DEADLINE, core.work_items.wait()).await.is_err() {
        logger.log(LogLevel::Warn, "close the work items: a create is still running");
    }
    // A database write a client gave up on goes on by itself, and seals through the vault.
    if tokio::time::timeout(CLOSE_DEADLINE, core.database.close()).await.is_err() {
        logger.log(LogLevel::Warn, "close the database connections: a write is still running");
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
    // Every tree was stopped above. What was detached from one and could not be told apart goes
    // before the data directory is given up.
    drop(left);
    close_store(&core.store, workspaces, CLOSE_DEADLINE, |why| abandon(&state, &logger, why)).await;
    logger.log(LogLevel::Info, "fugue-hostd stopped");
    Ok(stop_code.load(Ordering::Acquire))
}

fn main() -> ExitCode {
    fugue_platform::panics::install();
    // First of all: run as the launcher of a child, this program only becomes that child.
    if let Some(code) = fugue_platform::nofile::launch(std::env::args_os().skip(1)) {
        return code;
    }
    open_files::raise();
    let Some(command) = cli::parse(std::env::args_os().skip(1)) else {
        report(format_args!("unknown arguments\n{}", cli::USAGE));
        return ExitCode::from(cli::EXIT_USAGE);
    };
    if command == Command::Version {
        let _ = writeln!(std::io::stdout(), "fugue-hostd {HOST_VERSION}");
        return ExitCode::SUCCESS;
    }
    // A host the app started outlives it: a session of its own, so a signal to the app's process
    // group does not reach it. The desktop leaves this to the host; a process that already leads
    // its group cannot, and serves as it is.
    if command == (Command::Serve { app_idle_grace: true }) {
        let _ = rustix::process::setsid();
    }
    match run(command) {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            report(err);
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<u8, String> {
    let config = Config::from_env(|key| std::env::var_os(key)).map_err(|e| e.to_string())?;
    match command {
        // Adopted before anything is spawned (FUG-655). Here and not further in: the tests run the
        // daemon in their own process.
        Command::Serve { app_idle_grace } => orphans::only_adopting(fugue_process::adopt_orphans, || {
            let runtime = build_runtime().map_err(|e| format!("failed to start runtime: {e}"))?;
            run_to_exit(runtime, run_daemon(config, app_idle_grace))
        }),
        Command::RestoreBackup { name } => {
            let data_dir = config.data_dir.map_or_else(default_data_dir, Ok)?;
            Ok(cli::restore(&data_dir, name.as_deref()))
        }
        Command::Version => Ok(0),
    }
}

#[cfg(test)]
#[path = "tests/main.rs"]
mod tests;
