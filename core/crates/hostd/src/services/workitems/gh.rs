//! Running the user's `gh`: the port of `gh_runner.go` and of the queries of `pr_reader.go`.
//!
//! The binary is the one on the host's `PATH` at start, as an absolute path, so a repository
//! cannot bring its own. It gets the allowlisted part of the host's environment and nothing of
//! Fugue's, no terminal, no prompt, no pager and no colour, arguments that are never a shell's,
//! and a branch only as the value of `--head=`. Its output is capped, one runs at a time and its
//! whole process group is stopped on every path. What it prints is read and then forgotten: no
//! error or log line carries a byte of it.
//!
//! A caller waits [`Limits::wait`] for an answer and no longer, but the `gh` it started runs on
//! to [`Limits::hard`]: `gh` may be refreshing its login, which an interruption can lose. So
//! [`Gh::close`] gives a running one its deadline before a signal.
//!
//! Callers: `refresh`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_process::{filter_env, Env, LineReader, Options, OutputPipe, Process, ProcessHost, ReadError};
use fugue_vendor_contract::resolve_binary;
use serde::Deserialize;
use tokio::sync::{oneshot, Mutex, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

use super::pr::{parse_list, valid_branch, PullRequest};

/// `DefaultGHTimeout`: how long a caller waits.
pub(super) const WAIT: Duration = Duration::from_secs(10);
/// How long a `gh` may run.
const HARD: Duration = Duration::from_secs(60);
/// How long one refresh goes on starting `gh`.
const REFRESH: Duration = Duration::from_secs(60);
/// `ghStdoutLimit`.
const OUTPUT_LIMIT: usize = 1024 * 1024;
/// How many requests of a repository are asked for, fewer each time the answer is over the cap:
/// some forty checks on each of a hundred requests pass it.
const LIMITS: [u32; 3] = [100, 30, 10];
/// The same for one branch, after `gh`'s own limit of 30.
const BRANCH_LIMITS: [u32; 2] = [10, 3];
const FIELDS: &str = "--json=number,title,url,state,isDraft,headRefName,reviewDecision,statusCheckRollup,updatedAt";

/// `GHEnvAllowlist`: what `gh` needs to find its own configuration and login.
const ALLOWED: [&str; 11] = [
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "GH_CONFIG_DIR",
    "XDG_CONFIG_HOME",
    "GH_HOST",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
];

/// No prompt, pager, colour or update check, of `gh` or of the git it runs.
const QUIET: [(&str, &str); 12] = [
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_PAGER", "cat"),
    ("PAGER", "cat"),
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_PAGER", "cat"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GH_TELEMETRY", "false"),
    // What it says is matched in English.
    ("LC_ALL", "C"),
];

/// Where `gh` looks for its configuration: a relative one would be in the repository it runs in.
const DIRECTORIES: [&str; 3] = ["HOME", "GH_CONFIG_DIR", "XDG_CONFIG_HOME"];

/// How long each step of a run may take.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub(super) wait: Duration,
    pub(super) hard: Duration,
    pub(super) refresh: Duration,
}

impl Limits {
    /// `wait` for an answer, and the usual hard limit, or `wait` if that is longer.
    pub(super) fn waiting(wait: Duration) -> Self {
        Self { wait, hard: wait.max(HARD), refresh: REFRESH }
    }
}

/// Why a query gave nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failed {
    /// It ran past its time.
    TimedOut,
    /// The directory is no repository of GitHub. Not an error.
    NotGitHub,
    /// It printed something else than the list asked for.
    Malformed,
    /// It printed more than is read.
    TooLarge,
    /// It could not be started, was killed or ended with a failure.
    Unavailable,
}

impl Failed {
    /// The word of a log line.
    pub(super) const fn word(self) -> &'static str {
        match self {
            Self::TimedOut => "timed out",
            Self::NotGitHub => "not a GitHub repository",
            Self::Malformed => "printed something else than asked",
            Self::TooLarge => "printed more than is read",
            Self::Unavailable => "failed",
        }
    }
}

/// What a run printed and how it ended.
struct Ran {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    code: i32,
}

/// `PATH` without its relative entries: `gh` looks for git there, from inside a repository.
fn absolute_path(path: &std::ffi::OsStr) -> OsString {
    let kept: Vec<&[u8]> = path.as_bytes().split(|b| *b == b':').filter(|entry| entry.first() == Some(&b'/')).collect();
    OsString::from_vec(kept.join(&b':'))
}

#[derive(Deserialize)]
struct Auth {
    hosts: HashMap<String, Vec<Account>>,
}

#[derive(Deserialize)]
struct Account {
    state: String,
}

/// Whether the active account of `host`, or of any host when none is named, is signed in, as
/// `gh auth status --active --json=hosts` says: one bad account of another does not count. `None`
/// for an output that is not that; an error when `gh` could not tell.
fn judge(stdout: &[u8], host: Option<&str>) -> Option<Result<bool, Failed>> {
    let auth: Auth = serde_json::from_slice(stdout).ok()?;
    let used = auth.hosts.iter().filter(|(name, _)| host.is_none_or(|host| name.eq_ignore_ascii_case(host)));
    let states: Vec<&str> = used.flat_map(|(_, accounts)| accounts).map(|account| account.state.as_str()).collect();
    if states.contains(&"success") {
        Some(Ok(true))
    } else if states.contains(&"timeout") {
        Some(Err(Failed::TimedOut))
    } else {
        Some(Ok(false))
    }
}

pub(super) struct Gh {
    binary: Option<PathBuf>,
    env: Env,
    /// `GH_HOST`, the one host `gh` is used on when it is set.
    host: Option<String>,
    processes: ProcessHost,
    limits: Limits,
    /// Held by the one `gh` that runs, also past the wait for it.
    turn: Arc<Mutex<()>>,
    /// Nothing more starts.
    closed: CancellationToken,
    /// What still runs is stopped.
    cut: CancellationToken,
    runs: AtomicU64,
}

impl Gh {
    /// `gh` as the `PATH` of `host_env` has it now. `processes` stops what is left of it when the
    /// host does.
    pub(super) fn new(host_env: &[(OsString, OsString)], processes: ProcessHost, limits: Limits) -> Self {
        let relative = |name: &OsString, value: &OsString| {
            DIRECTORIES.iter().any(|directory| name == directory) && !value.as_bytes().starts_with(b"/")
        };
        let base: Vec<(OsString, OsString)> = host_env
            .iter()
            .filter(|(name, value)| !relative(name, value))
            .map(|(name, value)| (name.clone(), if name == "PATH" { absolute_path(value) } else { value.clone() }))
            .collect();
        let value = |wanted: &str| base.iter().find(|(name, _)| name == wanted).map(|(_, value)| value.clone());
        let binary = resolve_binary("gh", Path::new("gh"), &value("PATH").unwrap_or_default()).ok();
        let host = value("GH_HOST").and_then(|host| host.into_string().ok()).filter(|host| !host.is_empty());
        let env = filter_env(base, &ALLOWED, [], QUIET);
        let (turn, closed, cut) = (Arc::default(), CancellationToken::new(), CancellationToken::new());
        Self { binary, env, host, processes, limits, turn, closed, cut, runs: AtomicU64::new(0) }
    }

    pub(super) fn found(&self) -> bool {
        self.binary.is_some()
    }

    /// Takes no more, lets a running `gh` end within `deadline` and stops it then.
    pub(super) async fn close(&self, deadline: Duration) {
        self.closed.cancel();
        if tokio::time::timeout(deadline, self.turn.lock()).await.is_err() {
            self.cut.cancel();
            // A kill, which the process host bounds.
            let _ = tokio::time::timeout(deadline, self.turn.lock()).await;
        }
    }

    /// `gh auth status`: whether it says it is signed in. A `gh` too old to say it in JSON is
    /// judged by how it ends, which one bad account of any host decides.
    pub(super) async fn signed_in(&self, root: &Path) -> Result<bool, Failed> {
        let status = ["auth".into(), "status".into()];
        let detailed = [status.as_slice(), &["--active".into(), "--json=hosts".into()]].concat();
        let ran = self.run(root, &detailed).await?;
        if ran.code == 0 {
            if let Some(said) = judge(&ran.stdout, self.host.as_deref()) {
                return said;
            }
        }
        Ok(self.run(root, &status).await?.code == 0)
    }

    /// The latest pull requests of the repository at `root`.
    pub(super) async fn of_repository(&self, root: &Path) -> Result<Vec<PullRequest>, Failed> {
        let mut listed = Err(Failed::TooLarge);
        for limit in LIMITS {
            listed = self.list(root, &[format!("--limit={limit}").into()]).await;
            if listed.as_ref().err() != Some(&Failed::TooLarge) {
                break;
            }
        }
        listed
    }

    /// The pull requests of `branch`. A name `gh` could read as anything else is refused.
    pub(super) async fn of_branch(&self, root: &Path, branch: &str) -> Result<Vec<PullRequest>, Failed> {
        if !valid_branch(branch) {
            return Err(Failed::Unavailable);
        }
        let head = OsString::from(format!("--head={branch}"));
        let mut listed = self.list(root, std::slice::from_ref(&head)).await;
        for limit in BRANCH_LIMITS {
            if listed.as_ref().err() != Some(&Failed::TooLarge) {
                break;
            }
            listed = self.list(root, &[head.clone(), format!("--limit={limit}").into()]).await;
        }
        listed
    }

    async fn list(&self, root: &Path, filter: &[OsString]) -> Result<Vec<PullRequest>, Failed> {
        let mut args: Vec<OsString> = vec!["pr".into(), "list".into(), "--state=all".into()];
        args.extend_from_slice(filter);
        args.push(FIELDS.into());
        let ran = self.run(root, &args).await?;
        if ran.code != 0 {
            let said = String::from_utf8_lossy(&ran.stderr).to_lowercase();
            let elsewhere = [
                "not a git repository",
                "none of the git remotes configured for this repository point to a known github host",
                "no git remotes",
                "could not determine base repository",
            ];
            return Err(if elsewhere.iter().any(|reason| said.contains(reason)) { Failed::NotGitHub } else { Failed::Unavailable });
        }
        parse_list(&ran.stdout).ok_or(Failed::Malformed)
    }

    /// One `gh`, after the one before it. The wait for both together is bounded; a `gh` that
    /// was started goes on without the caller.
    async fn run(&self, root: &Path, args: &[OsString]) -> Result<Ran, Failed> {
        let binary = self.binary.clone().filter(|_| root.is_absolute()).ok_or(Failed::Unavailable)?;
        let mut argv = vec![binary.into_os_string()];
        argv.extend_from_slice(args);
        let options = Options {
            argv,
            cwd: Some(root.to_owned()),
            env: self.env.clone(),
            session_id: format!("gh-{}", self.runs.fetch_add(1, Ordering::Relaxed)),
            stdout_frame_limit: OUTPUT_LIMIT,
            ..Options::default()
        };
        let answered = async {
            let turn = Arc::clone(&self.turn).lock_owned().await;
            if self.closed.is_cancelled() {
                return Err(Failed::Unavailable);
            }
            let (answer, answered) = oneshot::channel();
            let run = Run { processes: self.processes.clone(), options, hard: self.limits.hard, cut: self.cut.clone() };
            tokio::spawn(run.finish(turn, answer));
            answered.await.unwrap_or(Err(Failed::Unavailable))
        };
        tokio::time::timeout(self.limits.wait, answered).await.unwrap_or(Err(Failed::TimedOut))
    }
}

/// What the task of one `gh` owns, so that it needs no caller.
struct Run {
    processes: ProcessHost,
    options: Options,
    hard: Duration,
    cut: CancellationToken,
}

impl Run {
    async fn finish(self, turn: OwnedMutexGuard<()>, answer: oneshot::Sender<Result<Ran, Failed>>) {
        let ran = self.ran().await;
        // The next may start before this one's caller reads its answer.
        drop(turn);
        // A caller that stopped waiting takes no answer.
        let _ = answer.send(ran);
    }

    async fn ran(self) -> Result<Ran, Failed> {
        let process = Arc::new(self.processes.spawn(self.options).await.map_err(|_| Failed::Unavailable)?);
        let guard = Stopped(self.processes.clone(), Some(Arc::clone(&process)));
        process.close_stdin().await;
        let read = async {
            let stdout = collect(process.take_stdout().ok_or(Failed::Unavailable)?).await?;
            Ok((stdout, process.wait().await.ok_or(Failed::Unavailable)?))
        };
        let ended = tokio::select! {
            ended = tokio::time::timeout(self.hard, read) => ended.unwrap_or(Err(Failed::TimedOut)),
            () = self.cut.cancelled() => Err(Failed::Unavailable),
        };
        // A cut stops with no more grace.
        guard.stop(&self.cut).await;
        if process.start_failure().is_some() {
            return Err(Failed::Unavailable);
        }
        let (stdout, exit) = ended?;
        // Ended by a signal: what it says it exited with means nothing.
        let code = exit.code.ok_or(Failed::Unavailable)?;
        Ok(Ran { stdout, stderr: process.stderr_ring().tail(), code })
    }
}

/// Stops the process group, also when the call that started it is dropped.
struct Stopped(ProcessHost, Option<Arc<Process>>);

impl Stopped {
    async fn stop(mut self, cut: &CancellationToken) {
        if let Some(process) = &self.1 {
            let kill_at_once = if cut.is_cancelled() { cut } else { self.0.closing() };
            process.stop(kill_at_once).await;
            self.1 = None;
        }
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        if let Some(process) = self.1.take() {
            self.0.stop_detached(process);
        }
    }
}

/// The whole of stdout, within the cap.
async fn collect(mut lines: LineReader<OutputPipe>) -> Result<Vec<u8>, Failed> {
    let mut out = Vec::new();
    loop {
        match lines.read_line().await {
            Ok(line) if out.len() + line.len() < OUTPUT_LIMIT => {
                out.extend_from_slice(&line);
                out.push(b'\n');
            }
            Ok(_) | Err(ReadError::TooLarge) => return Err(Failed::TooLarge),
            Err(ReadError::End) => return Ok(out),
            Err(_) => return Err(Failed::Unavailable),
        }
    }
}
