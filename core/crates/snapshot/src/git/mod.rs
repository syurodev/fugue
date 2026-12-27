//! Running git: a fixed argument vector, no shell, an environment of its own and no configuration
//! but the shadow repository's. A command has its own process group; when it is over its time, or
//! its future is dropped, the whole group is killed, and the lease on the shadow repository is held
//! until the process is gone.

mod groups;
mod locate;
mod user;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::{children, nofile};
use rustix::process::{kill_process_group, Pid, Signal};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

pub(crate) use groups::Groups;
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

/// A work tree as the directory that is open, so that a path swapped for a link while git runs
/// leads nowhere else.
#[derive(Clone)]
pub(crate) struct Held {
    pub(crate) work_tree: PathBuf,
    /// A path of the open directory itself.
    pub(crate) at: PathBuf,
}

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
    /// Commands on this work tree start inside it, and are not told its path.
    pub(crate) held: Option<Held>,
    pub(crate) groups: Groups,
}

/// The repository one command works on.
#[derive(Clone, Copy)]
pub(crate) struct Target<'a> {
    pub(crate) git_dir: &'a Path,
    pub(crate) work_tree: Option<&'a Path>,
    pub(crate) lease: Option<&'a Lease>,
}

/// Looks at the program before it is started, as the process host does with a vendor's: without a
/// launcher (`nofile`) the spawn is direct, which on macOS gives what is no program to the shell.
fn runnable(command: &Command) -> std::io::Result<()> {
    let made = command.as_std();
    nofile::check_image(Path::new(made.get_program()), made.get_current_dir())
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
    /// Its place among the commands under way; none for one that touches no repository.
    _member: Option<groups::Member>,
}

impl Running {
    #[cfg(test)]
    pub(crate) fn id(&self) -> Option<u32> {
        self.child.as_ref().and_then(Child::id)
    }

    pub(crate) fn stdin(&mut self) -> Result<ChildStdin> {
        self.child.as_mut().and_then(|child| child.stdin.take()).ok_or_else(|| error::internal("git has no stdin"))
    }

    pub(crate) fn stdout(&mut self) -> Result<ChildStdout> {
        self.child.as_mut().and_then(|child| child.stdout.take()).ok_or_else(|| error::internal("git has no stdout"))
    }

    fn stderr(&mut self) -> Result<tokio::process::ChildStderr> {
        self.child.as_mut().and_then(|child| child.stderr.take()).ok_or_else(|| error::internal("git has no stderr"))
    }

    /// Waits for the end of the command: its exit code, `None` when a signal ended it.
    async fn exit_code(mut self) -> Result<Option<i32>> {
        let Some(child) = self.child.as_mut() else { return Err(error::internal("git already ended")) };
        let status = child.wait().await.map_err(|err| error::io("wait for git", &err))?;
        self.child = None;
        Ok(status.code())
    }

    /// Waits for the end of the command; a failure names the verb and the exit code only.
    pub(crate) async fn finish(self) -> Result<()> {
        self.finish_accepting(0).await
    }

    /// [`Running::finish`] for a verb that says something with the exit code `also`.
    async fn finish_accepting(mut self, also: i32) -> Result<()> {
        let Some(child) = self.child.as_mut() else { return Err(error::internal("git already ended")) };
        let status = child.wait().await.map_err(|err| error::io("wait for git", &err))?;
        self.child = None;
        if status.success() || status.code() == Some(also) {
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
        let mut command = Command::from(nofile::command(self.program.as_os_str(), None));
        command.arg(joined("--git-dir", target.git_dir.as_os_str()));
        // Without `--work-tree` git takes the directory it starts in. It still turns it into a path
        // it may follow later, so nothing git reads from the work tree is ever stored.
        let held = self.held.as_ref().filter(|held| target.work_tree == Some(held.work_tree.as_path()));
        if let Some(tree) = target.work_tree.filter(|_| held.is_none()) {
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
        command.current_dir(held.map_or_else(|| target.work_tree.unwrap_or(target.git_dir), |held| held.at.as_path()));
        command.env_clear();
        command.env("PATH", &self.path).env("HOME", &self.no_home).env("XDG_CONFIG_HOME", &self.no_home);
        // `HOME` points at a directory that does not exist; this one holds also if it is made.
        command.env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_ATTR_NOSYSTEM", "1");
        command.env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0").env("LC_ALL", "C");
        command.env("GIT_INDEX_FILE", target.git_dir.join("index"));
        command
    }

    /// Starts `command`. Its standard error is dropped: it can repeat what git read.
    pub(crate) fn start(&self, command: Command, verb: &'static str, stdin: bool, lease: Option<&Lease>) -> Result<Running> {
        let stdin = if stdin { Stdio::piped() } else { Stdio::null() };
        self.launch(command, verb, stdin, Stdio::null(), lease)
    }

    fn launch(&self, mut command: Command, verb: &'static str, stdin: Stdio, stderr: Stdio, lease: Option<&Lease>) -> Result<Running> {
        command.stdin(stdin).stdout(Stdio::piped()).stderr(stderr);
        command.process_group(0).kill_on_drop(true);
        let started = runnable(&command).and_then(|()| self.groups.spawn(&mut command));
        let (child, member) = started.map_err(|err| error::io("start git", &err))?;
        Ok(Running { child: Some(child), lease: lease.cloned(), verb, _member: Some(member) })
    }

    /// Starts a command that touches no repository.
    fn start_quiet(mut command: Command) -> Result<Running> {
        command.stderr(Stdio::null()).process_group(0).kill_on_drop(true);
        let child = runnable(&command).and_then(|()| children::spawn(&mut command)).map_err(|err| error::io("start git", &err))?;
        Ok(Running { child: Some(child), lease: None, verb: "config", _member: None })
    }

    pub(crate) fn spawn(&self, target: Target<'_>, config: &[&str], verb: &'static str, args: &[&str], stdin: bool) -> Result<Running> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        self.start(self.command(target, config, verb, &args), verb, stdin, target.lease)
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
        within(self.timeout, "git", collect(self.start(command, verb, input.is_some(), target.lease)?, input, max, 0)).await
    }

    /// [`Git::run`] with input for a verb that exits 1 to say that there is nothing.
    pub(crate) async fn query(&self, target: Target<'_>, verb: &'static str, args: &[&str], input: &[u8], max: usize) -> Result<Vec<u8>> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let command = self.command(target, &[], verb, &args);
        within(self.timeout, "git", collect(self.start(command, verb, true, target.lease)?, Some(input), max, 1)).await
    }

    /// [`Git::output`] that also gives the warnings, which name paths and so must not be logged.
    pub(crate) async fn output_noting(
        &self,
        target: Target<'_>,
        verb: &'static str,
        args: &[&OsStr],
        max: usize,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let command = self.command(target, &[], verb, args);
        let mut running = self.launch(command, verb, Stdio::null(), Stdio::piped(), target.lease)?;
        let stderr = running.stderr()?;
        let both = async {
            let (out, warnings) = tokio::join!(collect(running, None, max, 0), kept_warnings(stderr));
            Ok((out?, warnings?))
        };
        within(self.timeout, "git", both).await
    }

    /// Runs a verb that only checks, reading all it says and keeping none: whether it found a
    /// fault, which its own exit or an `error:` line tells. One that was killed found nothing.
    pub(crate) async fn finds_fault(&self, target: Target<'_>, verb: &'static str, args: &[&str]) -> Result<bool> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let command = self.command(target, &[], verb, &args);
        let mut running = self.launch(command, verb, Stdio::null(), Stdio::piped(), target.lease)?;
        let (mut stdout, stderr) = (running.stdout()?, running.stderr()?);
        let checked = async {
            let mut nothing = tokio::io::sink();
            let (drained, warnings) = tokio::join!(tokio::io::copy(&mut stdout, &mut nothing), kept_warnings(stderr));
            drained.map_err(|err| error::io("read from git", &err))?;
            let named = warnings?.split(|b| *b == b'\n').any(|line| line.starts_with(b"error:"));
            let code = running.exit_code().await?;
            // A git that could not be run found nothing, and the repository must not be given up.
            if code == Some(i32::from(nofile::EXIT_NOT_STARTED)) {
                return Err(error::unavailable("git could not be started"));
            }
            Ok(code.is_some_and(|code| code != 0) || (code.is_some() && named))
        };
        within(self.timeout, "git", checked).await
    }

    /// Runs a verb that removes objects, holding `lock` as its standard input: the lock lasts as
    /// long as the process, also when the host that started it is gone.
    pub(crate) async fn run_holding(&self, target: Target<'_>, verb: &'static str, args: &[&str], lock: std::fs::File) -> Result<()> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let command = self.command(target, &[], verb, &args);
        let running = self.launch(command, verb, Stdio::from(lock), Stdio::null(), target.lease)?;
        within(self.timeout, "git", collect(running, None, 1 << 20, 0)).await.map(drop)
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

/// The most bytes of warnings looked at.
const MAX_WARNINGS: u64 = 1 << 20;

/// The start of what git says on its standard error. The rest is read and dropped, so that git does
/// not wait for a reader.
async fn kept_warnings(mut stderr: tokio::process::ChildStderr) -> Result<Vec<u8>> {
    let mut kept = Vec::new();
    let read = (&mut stderr).take(MAX_WARNINGS).read_to_end(&mut kept).await;
    let rest = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    read.and(rest).map(|_| kept).map_err(|err| error::io("read from git", &err))
}

async fn collect(mut running: Running, input: Option<&[u8]>, max: usize, also: i32) -> Result<Vec<u8>> {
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
    running.finish_accepting(also).await?;
    Ok(out)
}

pub(crate) use user::{harmless, user_files};
