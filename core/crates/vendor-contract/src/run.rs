//! The bounded runners of a vendor CLI's own commands (version, login status, listing, login).
//! Every command runs under the process supervisor, with the environment the caller built, a
//! capped output and a stop of the whole tree on every path. Its output is untrusted and is
//! neither logged nor kept beyond the result. A stop whose caller cancels it kills the tree at
//! once, with no graceful step.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_process::{Env, LineReader, Options, OutputPipe, Process, ProcessHost, ReadError};
use tokio_util::sync::CancellationToken;

use crate::port::LoginState;

/// The bound of the version command.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// The bound of one login status command.
pub const LOGIN_STATUS_TIMEOUT: Duration = Duration::from_secs(5);
/// The cap of the version command's output.
pub const VERSION_OUTPUT_LIMIT: usize = 4 * 1024;
/// The cap of a status command's output.
pub const STATUS_OUTPUT_LIMIT: usize = 16 * 1024;

/// One command. It has no `Debug`: the environment may hold secrets.
#[derive(Clone, Default)]
#[allow(missing_docs)]
pub struct Command {
    /// The vendor name, for errors.
    pub name: &'static str,
    /// The absolute path a probe resolved.
    pub path: PathBuf,
    /// Literals of the adapter, never client input.
    pub args: Vec<OsString>,
    pub env: Env,
    pub cwd: Option<PathBuf>,
    /// Names the containment scope; never a session id.
    pub process_id: String,
    pub xdg_runtime_dir: String,
}

impl Command {
    fn options(&self, limit: usize) -> Options {
        let mut argv = vec![self.path.clone().into_os_string()];
        argv.extend(self.args.iter().cloned());
        Options {
            argv,
            cwd: self.cwd.clone(),
            env: self.env.clone(),
            session_id: self.process_id.clone(),
            xdg_runtime_dir: self.xdg_runtime_dir.clone(),
            stdout_frame_limit: limit,
            ..Options::default()
        }
    }
}

/// What a command printed and how it ended. `ran` is false when it was cut off by the output cap or
/// ended by a signal: the exit code is then meaningless.
#[derive(Clone, Default)]
#[allow(missing_docs)]
pub struct CommandResult {
    pub stdout: String,
    pub exit_code: i32,
    pub ran: bool,
}

/// Turns a binary name or path into the absolute path that may run. A name that resolves inside the
/// current directory is refused, so that a workspace cannot plant a vendor binary.
pub fn resolve_binary(vendor: &str, binary: &Path, search_path: &OsStr) -> Result<PathBuf, Error> {
    use std::os::unix::fs::PermissionsExt;
    let error = |code, what: &str| Error::new(code, format!("{vendor} binary {what}"));
    if binary.as_os_str().is_empty() {
        return Err(error(Code::InvalidArgument, "is empty"));
    }
    let runs = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if binary.components().count() > 1 {
        if !binary.is_absolute() {
            return Err(error(Code::InvalidArgument, "must be an absolute path"));
        }
        return if runs(binary) { Ok(binary.to_owned()) } else { Err(error(Code::NotFound, "not found")) };
    }
    for dir in std::env::split_paths(search_path) {
        let candidate = if dir.as_os_str().is_empty() { PathBuf::from(".").join(binary) } else { dir.join(binary) };
        if runs(&candidate) {
            return if candidate.is_absolute() {
                Ok(candidate)
            } else {
                Err(error(Code::PermissionDenied, "resolves inside the current directory"))
            };
        }
    }
    Err(error(Code::NotFound, "not found"))
}

/// Reads whole frames until the stream ends; `None` when it passed the cap or failed.
async fn collect(mut lines: LineReader<OutputPipe>, limit: usize) -> Option<String> {
    let mut out = Vec::new();
    loop {
        match lines.read_line().await {
            Ok(line) if out.len() + line.len() < limit => {
                out.extend_from_slice(&line);
                out.push(b'\n');
            }
            Err(ReadError::End) => return Some(String::from_utf8_lossy(&out).into_owned()),
            _ => return None,
        }
    }
}

async fn stop(name: &str, process: &Process, cancel: &CancellationToken) -> Result<(), Error> {
    let outcome = process.stop(cancel).await;
    match outcome.kill_error {
        Some(cause) => Err(Error::wrap(Code::Internal, format!("stop the {name} command"), cause)),
        None => Ok(()),
    }
}

/// Stops the tree of a command whose caller went away; the host's shutdown waits for that stop.
struct StopOnDrop(ProcessHost, Option<Arc<Process>>);

impl StopOnDrop {
    async fn stop(mut self, name: &str, cancel: &CancellationToken) -> Result<(), Error> {
        let Some(process) = self.1.clone() else { return Ok(()) };
        let stopped = stop(name, &process, cancel).await;
        self.1 = None;
        stopped
    }
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let Some(process) = self.1.take() {
            self.0.stop_detached(process);
        }
    }
}

/// Runs one command to its end with nothing on stdin. A timeout or a cancel is a typed error, and
/// the tree is stopped before the call returns; a cancel kills it at once. A command cancelled
/// already is not started. A future dropped half way still stops it.
pub async fn run_command(
    host: &ProcessHost,
    command: &Command,
    limit: usize,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<CommandResult, Error> {
    if command.path.as_os_str().is_empty() || command.name.is_empty() || limit == 0 {
        return Err(Error::new(Code::InvalidArgument, "the command runner needs a vendor name, a binary path and an output limit"));
    }
    let canceled = || Error::new(Code::Canceled, format!("{} command was canceled", command.name));
    if cancel.is_cancelled() {
        return Err(canceled());
    }
    let process = Arc::new(host.spawn(command.options(limit)).await?);
    let guard = StopOnDrop(host.clone(), Some(Arc::clone(&process)));
    process.close_stdin().await;
    let read = async {
        let lines = process.take_stdout()?;
        let stdout = collect(lines, limit).await?;
        Some((stdout, process.wait().await?))
    };
    let ended = tokio::select! {
        read = tokio::time::timeout(timeout, read) => read,
        () = cancel.cancelled() => {
            guard.stop(command.name, cancel).await?;
            return Err(canceled());
        }
    };
    guard.stop(command.name, cancel).await?;
    // A cancel that arrived while the tree was stopped is still a cancel.
    if cancel.is_cancelled() {
        return Err(canceled());
    }
    // The launcher's 127 is no answer of the CLI: it never ran.
    if let Some(error) = process.start_failure() {
        return Err(error);
    }
    match ended {
        Err(_) => Err(Error::new(Code::DeadlineExceeded, format!("{} command timed out", command.name))),
        Ok(None) => Ok(CommandResult::default()),
        Ok(Some((stdout, exit))) => Ok(CommandResult { stdout, exit_code: exit.code.unwrap_or(0), ran: exit.code.is_some() }),
    }
}

/// Runs the CLI's own login status command and lets `classify` read it. Anything the CLI does not
/// state clearly, a failure or a timeout is `unknown`; only the caller's cancel is an error.
pub async fn probe_login(
    host: &ProcessHost,
    command: &Command,
    classify: impl Fn(&CommandResult) -> LoginState,
    cancel: &CancellationToken,
) -> Result<LoginState, Error> {
    match run_command(host, command, STATUS_OUTPUT_LIMIT, LOGIN_STATUS_TIMEOUT, cancel).await {
        Ok(result) if result.ran => Ok(classify(&result)),
        Err(error) if cancel.is_cancelled() => Err(error),
        _ => Ok(LoginState::Unknown),
    }
}

/// One running login command. The lines it prints are relayed to the client verbatim and are never
/// logged or parsed for a decision: only the status command says whether a login succeeded.
pub struct LoginRun {
    host: ProcessHost,
    process: Arc<Process>,
    lines: Option<tokio::sync::mpsc::Receiver<Secret<String>>>,
}

/// Lines buffered while the relay is between reads; an extra one is dropped.
const LOGIN_LINE_BUFFER: usize = 64;

/// Starts the CLI's own login command and returns at once. Dropping the run stops the tree.
pub async fn start_login(host: &ProcessHost, command: &Command) -> Result<LoginRun, Error> {
    let mut options = command.options(0);
    options.stderr_lines = true;
    let process = Arc::new(host.spawn(options).await?);
    let (send, lines) = tokio::sync::mpsc::channel(LOGIN_LINE_BUFFER);
    for reader in [process.take_stdout(), process.take_stderr()].into_iter().flatten() {
        tokio::spawn(pump(reader, send.clone(), host.clone(), Arc::clone(&process)));
    }
    Ok(LoginRun { host: host.clone(), process, lines: Some(lines) })
}

/// Relays one stream; an unreadable one stops the child, which must not block on a full pipe.
async fn pump(
    mut reader: LineReader<OutputPipe>,
    send: tokio::sync::mpsc::Sender<Secret<String>>,
    host: ProcessHost,
    process: Arc<Process>,
) {
    loop {
        match reader.read_line().await {
            Ok(line) => {
                let _ = send.try_send(Secret::new(String::from_utf8_lossy(&line).into_owned()));
            }
            Err(ReadError::End) => return,
            Err(_) => {
                process.stop(host.closing()).await;
                return;
            }
        }
    }
}

impl LoginRun {
    /// The next line, `None` once both streams ended or after [`Self::take_lines`].
    pub async fn next_line(&mut self) -> Option<Secret<String>> {
        self.lines.as_mut()?.recv().await
    }

    /// Hands the lines out, once, so that they are read while another task waits for, writes to
    /// or stops this run. Dropping this run still stops the process.
    pub fn take_lines(&mut self) -> Option<tokio::sync::mpsc::Receiver<Secret<String>>> {
        self.lines.take()
    }

    /// Writes one pasted code line to the CLI's stdin.
    pub async fn write_code(&self, code: &Secret<String>) -> Result<(), Error> {
        self.process.write_line(code.reveal().as_bytes()).await
    }

    /// Waits for the process: the exit code, `None` when a signal ended it.
    pub async fn wait(&self) -> Option<i32> {
        self.process.wait().await.and_then(|exit| exit.code)
    }

    /// Stops the process group; `cancel` cuts the graceful steps to a kill.
    pub async fn stop(&self, cancel: &CancellationToken) -> Result<(), Error> {
        stop("login", &self.process, cancel).await
    }
}

impl Drop for LoginRun {
    fn drop(&mut self) {
        self.host.stop_detached(Arc::clone(&self.process));
    }
}
