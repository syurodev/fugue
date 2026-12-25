//! Running git: a fixed argument vector, no shell, an environment of its own and no configuration
//! but the shadow repository's. A command has its own process group; when it is over its time, or
//! its future is dropped, the whole group is killed, and the lease on the shadow repository is held
//! until the process is gone.

mod locate;
mod user;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use rustix::process::{kill_process_group, Pid, Signal};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

pub use locate::{locate, Availability, LocateOptions, MIN_GIT_VERSION};

use crate::error::{self, Result};

/// The variables of the host that git may be given, and where the user's own ignore rules are.
#[derive(Debug, Clone, Default)]
pub struct HostEnv {
    pub path: OsString,
    pub home: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
}

impl HostEnv {
    /// The environment of this process.
    pub fn from_process() -> Self {
        let dir = |name| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        Self { path: std::env::var_os("PATH").unwrap_or_default(), home: dir("HOME"), xdg_config_home: dir("XDG_CONFIG_HOME") }
    }
}

/// Held by whoever works on one shadow repository.
pub(crate) type Lease = Arc<tokio::sync::OwnedMutexGuard<()>>;

/// The git program and what every command of one call is given.
#[derive(Clone)]
pub(crate) struct Git {
    pub(crate) program: PathBuf,
    pub(crate) path: OsString,
    /// A directory that does not exist, so that git finds no configuration of the user.
    pub(crate) no_home: PathBuf,
    /// The user's global ignore and attributes files: data git reads, which can run nothing.
    pub(crate) excludes: PathBuf,
    pub(crate) attributes: PathBuf,
    pub(crate) timeout: Duration,
}

/// The repository one command works on.
#[derive(Clone, Copy)]
pub(crate) struct Target<'a> {
    pub(crate) git_dir: &'a Path,
    pub(crate) work_tree: Option<&'a Path>,
    pub(crate) lease: Option<&'a Lease>,
}

fn joined(key: &str, value: &OsStr) -> OsString {
    let mut out = OsString::from(key);
    out.push("=");
    out.push(value);
    out
}

/// A running command. Dropping it before it ended kills its process group.
pub(crate) struct Running {
    child: Option<Child>,
    lease: Option<Lease>,
    verb: &'static str,
}

impl Running {
    pub(crate) fn stdin(&mut self) -> Result<ChildStdin> {
        self.child.as_mut().and_then(|child| child.stdin.take()).ok_or_else(|| error::internal("git has no stdin"))
    }

    pub(crate) fn stdout(&mut self) -> Result<ChildStdout> {
        self.child.as_mut().and_then(|child| child.stdout.take()).ok_or_else(|| error::internal("git has no stdout"))
    }

    /// Waits for the end of the command; a failure names the verb and the exit code only.
    pub(crate) async fn finish(mut self) -> Result<()> {
        let Some(child) = self.child.as_mut() else { return Err(error::internal("git already ended")) };
        let status = child.wait().await.map_err(|err| error::io("wait for git", &err))?;
        self.child = None;
        if status.success() {
            return Ok(());
        }
        let code = status.code().map_or_else(|| "a signal".to_owned(), |code| format!("exit {code}"));
        Err(error::Error::new(fugue_platform::errcode::Code::Unavailable, format!("snapshot: git {} failed with {code}", self.verb)))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        // The id is gone once the child was reaped, so no other process can be hit.
        if let Some(pid) = child.id().and_then(|id| i32::try_from(id).ok()).and_then(Pid::from_raw) {
            // Nothing to do if the group is already gone.
            let _ = kill_process_group(pid, Signal::KILL);
        }
        let lease = self.lease.take();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            // The next command must not start while this one could still finish a rename.
            runtime.spawn(async move {
                // A failed wait leaves nothing to repair.
                let _ = child.wait().await;
                drop(lease);
            });
        }
    }
}

impl Git {
    /// The command line and environment of one git verb.
    pub(crate) fn command(&self, target: Target<'_>, config: &[&str], verb: &str, args: &[&OsStr]) -> Command {
        let mut command = Command::new(&self.program);
        command.arg(joined("--git-dir", target.git_dir.as_os_str()));
        if let Some(tree) = target.work_tree {
            command.arg(joined("--work-tree", tree.as_os_str()));
        }
        for setting in ["core.quotePath=false", "core.hooksPath=/dev/null", "core.fsmonitor=false"] {
            command.arg("-c").arg(setting);
        }
        command.arg("-c").arg(joined("core.excludesFile", self.excludes.as_os_str()));
        command.arg("-c").arg(joined("core.attributesFile", self.attributes.as_os_str()));
        for setting in config {
            command.arg("-c").arg(setting);
        }
        command.arg(verb).args(args);
        command.current_dir(target.work_tree.unwrap_or(target.git_dir));
        command.env_clear();
        command.env("PATH", &self.path).env("HOME", &self.no_home).env("XDG_CONFIG_HOME", &self.no_home);
        command.env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_ATTR_NOSYSTEM", "1");
        command.env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0").env("LC_ALL", "C");
        command.env("GIT_INDEX_FILE", target.git_dir.join("index"));
        command
    }

    /// Starts `command`. Its standard error is dropped: it can repeat what git read.
    pub(crate) fn start(command: Command, verb: &'static str, stdin: bool, lease: Option<&Lease>) -> Result<Running> {
        let mut command = command;
        command.stdin(if stdin { Stdio::piped() } else { Stdio::null() });
        command.stdout(Stdio::piped()).stderr(Stdio::null());
        command.process_group(0).kill_on_drop(true);
        let child = command.spawn().map_err(|err| error::io("start git", &err))?;
        Ok(Running { child: Some(child), lease: lease.cloned(), verb })
    }

    /// Starts a command that touches no repository.
    fn start_quiet(mut command: Command) -> Result<Running> {
        command.stderr(Stdio::null()).process_group(0).kill_on_drop(true);
        let child = command.spawn().map_err(|err| error::io("start git", &err))?;
        Ok(Running { child: Some(child), lease: None, verb: "config" })
    }

    pub(crate) fn spawn(&self, target: Target<'_>, config: &[&str], verb: &'static str, args: &[&str], stdin: bool) -> Result<Running> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        Self::start(self.command(target, config, verb, &args), verb, stdin, target.lease)
    }

    /// Runs one verb to its end and returns its output, which may not be longer than `max`.
    pub(crate) async fn output(
        &self,
        target: Target<'_>,
        verb: &'static str,
        args: &[&OsStr],
        input: Option<&[u8]>,
        max: usize,
    ) -> Result<Vec<u8>> {
        let command = self.command(target, &[], verb, args);
        within(self.timeout, "git", collect(Self::start(command, verb, input.is_some(), target.lease)?, input, max)).await
    }

    /// [`Git::output`] with arguments that are plain text.
    pub(crate) async fn run(
        &self,
        target: Target<'_>,
        verb: &'static str,
        args: &[&str],
        input: Option<&[u8]>,
        max: usize,
    ) -> Result<Vec<u8>> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        self.output(target, verb, &args, input, max).await
    }
}

/// `work` within `limit`; what it started is dropped, and so killed, when the time is up.
pub(crate) async fn within<T>(limit: Duration, what: &'static str, work: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(limit, work).await.unwrap_or_else(|_| Err(error::timed_out(what)))
}

async fn collect(mut running: Running, input: Option<&[u8]>, max: usize) -> Result<Vec<u8>> {
    let stdin = match input {
        Some(_) => Some(running.stdin()?),
        None => None,
    };
    let stdout = running.stdout()?;
    let write = async {
        if let (Some(mut stdin), Some(input)) = (stdin, input) {
            // A git that stops reading says why with its exit status.
            let _ = stdin.write_all(input).await;
            let _ = stdin.shutdown().await;
        }
    };
    let read = async {
        let mut out = Vec::new();
        let read = stdout.take(max as u64 + 1).read_to_end(&mut out).await;
        read.map(|_| out).map_err(|err| error::io("read from git", &err))
    };
    let ((), out) = tokio::join!(write, read);
    let out = out?;
    if out.len() > max {
        return Err(error::too_large("git wrote more than its bound"));
    }
    running.finish().await?;
    Ok(out)
}

pub(crate) use user::user_files;
