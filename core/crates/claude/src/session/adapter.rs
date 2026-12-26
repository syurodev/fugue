//! The adapter: probe, session start, model listing and the CLI's own login.

use std::ffi::OsString;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_process::{Options, Process, ProcessHost, ReadError};
use fugue_transcript::Redactor;
use fugue_vendor_contract::{
    format_version, probe_login, resolve_binary, run_command, start_login, AccountHome, Adapter, Capability, Command, CommandResult,
    LoginRun, Model, PeerOwner, Probe, Session, Spawned, Spawning, StartSpec, DEFAULT_LISTING_TIMEOUT, DEFAULT_PROBE_TIMEOUT,
    VERSION_OUTPUT_LIMIT,
};
use futures::future::BoxFuture;
use tokio_util::sync::CancellationToken;

use super::launch::{listing_argv, probe_env, search_path};
use super::running::Running;
use super::start::ClaudeSession;
use crate::{capability, classify_login, control_request, model_listing, own_sign_in, ControlRequest, LOGIN_ARGS, LOGIN_STATUS_ARGS};

const NAME: &str = "claude";

/// What the host gives the adapter. Nothing is read from the process environment.
#[derive(Clone)]
pub struct ClaudeConfig {
    pub processes: ProcessHost,
    pub redactor: Arc<dyn Redactor>,
    pub ids: Arc<dyn IdGenerator>,
    /// The host's environment; only the allowlisted variables reach a child.
    pub host_env: Vec<(OsString, OsString)>,
    /// A name or an absolute path; empty means `claude` on `PATH`.
    pub binary: PathBuf,
    /// Where `systemd-run --user` works; empty means no scope.
    pub xdg_runtime_dir: String,
    /// The neutral directory of model listings; it must be absolute.
    pub listing_dir: PathBuf,
    pub handshake_timeout: Duration,
    /// Told each escalation step of a stop.
    pub on_escalation: Option<Arc<dyn Fn(&'static str) + Send + Sync>>,
}

impl ClaudeConfig {
    /// A configuration with the 30 second handshake budget and no scope or listing directory.
    pub fn new(processes: ProcessHost, redactor: Arc<dyn Redactor>, ids: Arc<dyn IdGenerator>) -> Self {
        Self {
            processes,
            redactor,
            ids,
            host_env: Vec::new(),
            binary: PathBuf::new(),
            xdg_runtime_dir: String::new(),
            listing_dir: PathBuf::new(),
            handshake_timeout: Duration::from_secs(30),
            on_escalation: None,
        }
    }
}

/// The Claude Code adapter.
#[derive(Clone)]
pub struct ClaudeAdapter {
    pub(super) config: Arc<ClaudeConfig>,
    pub(super) running: Arc<Running>,
}

/// Stops the listing process, also when the caller goes away.
struct StopOnDrop(ProcessHost, Option<Arc<Process>>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let Some(process) = self.1.take() {
            self.0.stop_detached(process);
        }
    }
}

impl ClaudeAdapter {
    pub fn new(config: ClaudeConfig) -> Self {
        Self { config: Arc::new(config), running: Arc::default() }
    }

    /// The CLI's file. A start asks for its place only and runs no status command: the host has
    /// asked already for an extra account, and asks nothing for the machine's own login.
    pub(super) fn resolve(&self) -> Result<PathBuf, Error> {
        let binary = if self.config.binary.as_os_str().is_empty() { PathBuf::from(NAME) } else { self.config.binary.clone() };
        resolve_binary(NAME, &binary, search_path(&self.config.host_env))
    }

    fn command(&self, path: PathBuf, args: &[&str], home: &AccountHome, dir: Option<&Path>) -> Result<Command, Error> {
        let id = self.config.ids.new_id().map_err(|_| Error::new(Code::Internal, "allocate a claude process identity"))?;
        Ok(Command {
            name: NAME,
            path,
            args: args.iter().map(OsString::from).collect(),
            env: probe_env(&self.config.host_env, home),
            cwd: dir.map(Path::to_owned),
            process_id: id,
            xdg_runtime_dir: self.config.xdg_runtime_dir.clone(),
        })
    }

    async fn probe_home(&self, home: &AccountHome, dir: Option<&Path>, cancel: &CancellationToken) -> Result<Probe, Error> {
        let path = self.resolve()?;
        let version = self.command(path.clone(), &["--version"], home, dir)?;
        let result = run_command(&self.config.processes, &version, VERSION_OUTPUT_LIMIT, DEFAULT_PROBE_TIMEOUT, cancel).await?;
        let version = if result.ran && result.exit_code == 0 { format_version(&result.stdout) } else { String::new() };
        let status = self.command(path.clone(), &LOGIN_STATUS_ARGS, home, dir)?;
        let own = AtomicBool::new(false);
        let classify = |result: &CommandResult| {
            own.store(own_sign_in(result), Ordering::Relaxed);
            classify_login(result)
        };
        let login = probe_login(&self.config.processes, &status, classify, cancel).await?;
        Ok(Probe { path, version, login, own_sign_in: own.into_inner(), capability: capability() })
    }

    /// Runs `claude auth login`; the CLI prints its URL and takes a pasted code. Cancelling
    /// `cancel` while the binary is looked at kills that look, and nothing is started.
    pub async fn login(&self, home: &AccountHome, cancel: &CancellationToken) -> Result<LoginRun, Error> {
        let path = if self.config.binary.is_absolute() { self.resolve()? } else { self.probe_home(home, None, cancel).await?.path };
        if cancel.is_cancelled() {
            return Err(Error::new(Code::Canceled, "the claude login was canceled"));
        }
        let command = self.command(path, &LOGIN_ARGS, home, None)?;
        start_login(&self.config.processes, &command).await
    }

    fn listing_dir(&self) -> Result<PathBuf, Error> {
        let dir = &self.config.listing_dir;
        if !dir.is_absolute() {
            return Err(Error::new(Code::FailedPrecondition, "the vendor listing directory is not configured"));
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|cause| Error::wrap(Code::Internal, "create the vendor listing directory", cause))?;
        Ok(dir.clone())
    }

    /// Lists the models with a short-lived process in the neutral directory; no model is called.
    pub async fn list_models(&self, home: &AccountHome) -> Result<Vec<Model>, Error> {
        let path = self.resolve()?;
        let dir = self.listing_dir()?;
        let id = format!("listing-{}", self.config.ids.new_id().map_err(|_| Error::new(Code::Internal, "claude listing identity"))?);
        let request_id = format!("{id}-initialize");
        let initialize = control_request(&request_id, &ControlRequest::Initialize)?;
        let options = Options {
            argv: listing_argv(&path)?,
            cwd: Some(dir),
            env: probe_env(&self.config.host_env, home),
            session_id: id,
            xdg_runtime_dir: self.config.xdg_runtime_dir.clone(),
            ..Options::default()
        };
        let process = Arc::new(self.config.processes.spawn(options).await?);
        let mut guard = StopOnDrop(self.config.processes.clone(), Some(Arc::clone(&process)));
        let listing = async {
            process.write_line(&initialize).await?;
            let mut lines = process.take_stdout().ok_or_else(|| Error::new(Code::Internal, "claude listing has no stdout"))?;
            loop {
                match lines.read_line().await {
                    Ok(line) => {
                        if let Some(models) = model_listing(&line, &request_id, self.config.redactor.as_ref()) {
                            // Read on to the end while the stop runs, or the pipe reads as held.
                            tokio::spawn(async move { while lines.read_line().await.is_ok() {} });
                            return models;
                        }
                    }
                    Err(ReadError::End) => return Err(Error::new(Code::Internal, "claude listing ended without an answer")),
                    Err(_) => return Err(Error::new(Code::Internal, "read the claude listing")),
                }
            }
        };
        let listed = tokio::time::timeout(DEFAULT_LISTING_TIMEOUT, listing)
            .await
            .unwrap_or_else(|_| Err(Error::new(Code::DeadlineExceeded, "claude model listing timed out")));
        process.close_stdin().await;
        process.stop(self.config.processes.closing()).await;
        guard.1 = None;
        process.start_failure().map_or(listed, Err)
    }
}

impl Adapter for ClaudeAdapter {
    fn probe<'a>(&'a self, home: &'a AccountHome, cancel: &'a CancellationToken) -> BoxFuture<'a, Result<Probe, Error>> {
        Box::pin(self.probe_home(home, None, cancel))
    }

    fn probe_in<'a>(&'a self, home: &'a AccountHome, dir: &'a Path, cancel: &'a CancellationToken) -> BoxFuture<'a, Result<Probe, Error>> {
        Box::pin(self.probe_home(home, Some(dir), cancel))
    }

    fn start<'a>(&'a self, spec: &'a StartSpec, spawning: Spawning) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        let (adapter, spec) = (self.clone(), spec.clone());
        Box::pin(async move {
            // On its own task: a dropped start finishes, and dropping its session stops the tree.
            let session = super::shared::detached(ClaudeSession::start(adapter, spec, Some(spawning))).await?;
            Ok(Box::new(session) as Box<dyn Session>)
        })
    }

    fn shutdown(&self, kill_after: Duration) -> BoxFuture<'_, ()> {
        Box::pin(self.running.shutdown(kill_after))
    }

    fn capability(&self) -> Capability {
        crate::capability()
    }

    fn list_models<'a>(&'a self, home: &'a AccountHome) -> BoxFuture<'a, Result<Vec<Model>, Error>> {
        Box::pin(ClaudeAdapter::list_models(self, home))
    }
}

impl ClaudeAdapter {
    /// [`ClaudeAdapter::open`] that is told the session's processes before the handshake.
    pub async fn open_recorded(
        &self,
        spec: &StartSpec,
        spawned: impl FnOnce(Arc<dyn PeerOwner>) + Send + 'static,
    ) -> Result<ClaudeSession, Error> {
        let spawning: Spawning = Box::new(move || Box::new(spawned) as Spawned);
        super::shared::detached(ClaudeSession::start(self.clone(), spec.clone(), Some(spawning))).await
    }

    /// [`Adapter::start`] with the concrete session, which also has the live controls.
    pub async fn open(&self, spec: &StartSpec) -> Result<ClaudeSession, Error> {
        super::shared::detached(ClaudeSession::start(self.clone(), spec.clone(), None)).await
    }
}
