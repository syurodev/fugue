//! The real machine behind `ensure_host`: the executable next to the app (or in the repository's `bin` for a cargo
//! run), the private log, the allowlisted environment with the login-shell PATH, a `std::process::Command` with no
//! shell, and a thread that reaps the host if it ends. `start_in_background` runs the whole start on its own thread
//! so the UI never waits on it.

use std::path::{Path, PathBuf};
use std::process::{Child as Process, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use fugue_hostlink::Prober;

use super::error::StartError;
use super::executable::{chooses_rust, host_name, resolve_host_binary, validate_executable, HostLocation, HOST_IMPL_ENV};
use super::host_env::host_environment;
use super::host_log::open_host_log;
use super::lifecycle::{ensure_host, Child, Deps, Started, RUST_STARTUP_DEADLINE, STARTUP_DEADLINE};
use super::login_path::resolve_host_path;
use super::private::uid;

/// The data directory this app uses: `$SYNX_FUGUE_DATA_DIR` (absolute) or `<user config dir>/Fugue`.
pub fn default_data_dir() -> Result<PathBuf, StartError> {
    fugue_hostlink::data_dir().map_err(|err| StartError::Untrusted(err.to_string()))
}

/// Whether this app starts the Rust host ([`HOST_IMPL_ENV`]).
pub fn rust_host_chosen() -> bool {
    chooses_rust(std::env::var_os(HOST_IMPL_ENV).as_deref())
}

/// What a start came to.
pub type Outcome = Result<Started, StartError>;

/// `<repository>/bin/<name>`, found from this crate's place in the tree (`desktop-gpui/crates/fugue-native`). Only a
/// build with the `dev-host` feature knows it (`fugue-app` enables it by default; packaging builds with
/// `--no-default-features`), so a packaged build never carries a path into a repository.
/// Only the directory is resolved; the binary itself stays as named, so a link in its place is refused by the checks.
#[cfg(feature = "dev-host")]
fn dev_binary(name: &str) -> Option<PathBuf> {
    let dir = std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../bin")).ok()?;
    Some(dir.join(name))
}

#[cfg(not(feature = "dev-host"))]
fn dev_binary(_name: &str) -> Option<PathBuf> {
    None
}

struct Running(Option<Process>, Option<i32>);

impl Child for Running {
    fn exit_code(&mut self) -> Option<i32> {
        if self.1.is_some() {
            return self.1;
        }
        let status = self.0.as_mut()?.try_wait().ok()??;
        self.1 = Some(status.code().unwrap_or(1));
        self.1
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The host outlives the app on purpose (it has its own idle grace). A thread reaps it if it ends later,
        // so it never stays a zombie of a long-running background app.
        if let Some(mut process) = self.0.take() {
            let _ = std::thread::Builder::new().name("host-reaper".into()).spawn(move || drop(process.wait()));
        }
    }
}

struct Real {
    data_dir: PathBuf,
    prober: Prober,
    started: Instant,
}

impl Real {
    fn spawn(&self) -> Result<Running, StartError> {
        let exe = std::env::current_exe().map_err(|e| StartError::Spawn(e.kind().to_string()))?;
        let exe_dir = exe.parent().unwrap_or(Path::new("/"));
        let name = host_name(std::env::var_os(HOST_IMPL_ENV).as_deref())?;
        let dev = dev_binary(name);
        let host = resolve_host_binary(&HostLocation { exe_dir, name, dev_binary: dev.as_deref() });
        validate_executable(&host)?;
        let log = open_host_log(&self.data_dir, uid())?;
        let stderr = log.try_clone().map_err(|e| StartError::Spawn(e.kind().to_string()))?;
        let env = host_environment(&|k| std::env::var_os(k), resolve_host_path(), &self.data_dir);
        let process = Command::new(&host)
            .args(["serve", "--app-idle-grace"])
            .current_dir(&self.data_dir)
            .env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(stderr))
            // Not a group leader, so the host can start its own session with `serve --app-idle-grace` and leave the terminal.
            .spawn()
            // The OS's own words: the kind of a file that is no program is only "uncategorized".
            .map_err(|e| StartError::Spawn(format!("{}: {e}", host.display())))?;
        Ok(Running(Some(process), None))
    }
}

impl Deps for Real {
    fn probe(&mut self) -> Result<(), fugue_hostlink::LinkError> {
        self.prober.probe(&self.data_dir)
    }
    fn launch(&mut self) -> Result<Box<dyn Child>, StartError> {
        let running = self.spawn()?;
        // The deadline counts from the spawn, not from the PATH lookup before it.
        self.started = Instant::now();
        Ok(Box::new(running))
    }
    fn deadline(&self) -> Duration {
        if rust_host_chosen() {
            RUST_STARTUP_DEADLINE
        } else {
            STARTUP_DEADLINE
        }
    }
    fn elapsed(&mut self) -> Duration {
        self.started.elapsed()
    }
    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// Starts the host (when none runs) on a new thread. The receiver yields one `Outcome`.
pub fn start_in_background(data_dir: PathBuf) -> Receiver<Outcome> {
    let (tx, rx) = channel();
    let spawned = std::thread::Builder::new().name("host-start".into()).spawn({
        let tx = tx.clone();
        move || {
            let outcome = match Prober::new() {
                Ok(prober) => ensure_host(&mut Real { data_dir, prober, started: Instant::now() }),
                Err(err) => Err(StartError::Spawn(err.kind().to_string())),
            };
            let _ = tx.send(outcome);
        }
    });
    if let Err(err) = spawned {
        let _ = tx.send(Err(StartError::Spawn(err.kind().to_string())));
    }
    rx
}
