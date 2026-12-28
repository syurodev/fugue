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
use std::sync::PoisonError;
use std::time::Duration;

use fugue_process::{filter_env, Env, Options, ProcessHost};
use fugue_vendor_contract::resolve_binary;
use serde::Deserialize;
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

mod run;
pub(super) mod session;

use run::{Ran, Run, Turn};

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
/// How many listings of a repository keep to a smaller limit before the next larger one is
/// tried again.
const WIDER_AFTER: u32 = 10;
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
    /// Its turn came after the time of the refresh, so it was not started.
    Late,
    /// What it was to be read for was gone when its turn came, so it was not started.
    Withdrawn,
    /// GitHub says the repository has no request of that number.
    NoRequest,
    /// GitHub does not resolve the repository: there is none, or not for this account.
    NoRepository,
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
            Self::Late => "was not started in time",
            Self::Withdrawn => "was not started",
            Self::NoRequest => "found no such request",
            Self::NoRepository => "could not resolve the repository",
            Self::Unavailable => "failed",
        }
    }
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
    /// Read for the status it names, and never printed.
    #[serde(default)]
    error: String,
}

impl Account {
    /// GitHub refused the credential, which is not the same as not having been asked.
    fn refused(&self) -> bool {
        self.state == "refresh_expired" || self.state == "error" && self.error.contains("HTTP 401")
    }
}

/// Whether the active account of `host`, or of any host when none is named, is signed in, as
/// `gh auth status --active --json=hosts` says: one bad account of another does not count. Signed
/// out only when every credential asked about was refused, or there is none; an account `gh`
/// could not check, offline for one, is an error. `None` for an output that is not that.
fn judge(stdout: &[u8], host: Option<&str>) -> Option<Result<bool, Failed>> {
    let auth: Auth = serde_json::from_slice(stdout).ok()?;
    let used = auth.hosts.iter().filter(|(name, _)| host.is_none_or(|host| name.eq_ignore_ascii_case(host)));
    let accounts: Vec<&Account> = used.flat_map(|(_, accounts)| accounts).collect();
    if accounts.iter().any(|account| account.state == "success") {
        Some(Ok(true))
    } else if accounts.iter().all(|account| account.refused()) {
        Some(Ok(false))
    } else {
        Some(Err(Failed::Unavailable))
    }
}

/// What a `gh` that ended with a failure in a repository means.
fn failure(stderr: &[u8]) -> Failed {
    let said = String::from_utf8_lossy(stderr).to_lowercase();
    let elsewhere = [
        "not a git repository",
        "none of the git remotes configured for this repository point to a known github host",
        "no git remotes",
        "could not determine base repository",
    ];
    if elsewhere.iter().any(|reason| said.contains(reason)) {
        Failed::NotGitHub
    } else if said.contains("could not resolve to a pullrequest") {
        Failed::NoRequest
    } else if said.contains("could not resolve to a repository") {
        Failed::NoRepository
    } else {
        Failed::Unavailable
    }
}

/// Asked when the turn of a `gh` comes: whether it is still to start.
pub(super) type StillWanted<'a> = &'a (dyn Fn() -> bool + Send + Sync);

/// For a `gh` nothing takes back.
pub(super) const ALWAYS: StillWanted<'static> = &|| true;

pub(super) struct Gh {
    binary: Option<PathBuf>,
    env: Env,
    /// `GH_HOST`, the one host `gh` is used on when it is set.
    host: Option<String>,
    processes: ProcessHost,
    limits: Limits,
    /// Held by the one `gh` that runs, also past the wait for it.
    turn: Turn,
    /// Nothing more starts.
    closed: CancellationToken,
    /// What still runs is killed; also cancelled when the process host closes.
    cut: CancellationToken,
    /// By root: where in [`LIMITS`] its list last fitted, and how many listings more keep to it.
    narrowed: std::sync::Mutex<HashMap<PathBuf, (usize, u32)>>,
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
        let (turn, closed, cut) = (Turn::default(), CancellationToken::new(), processes.closing().child_token());
        let (narrowed, runs) = (Default::default(), AtomicU64::new(0));
        Self { binary, env, host, processes, limits, turn, closed, cut, narrowed, runs }
    }

    pub(super) fn found(&self) -> bool {
        self.binary.is_some()
    }

    /// Whether no `gh` runs.
    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        self.turn.lock.try_lock().is_ok()
    }

    /// How many wait for their turn.
    #[cfg(test)]
    pub(super) fn queued(&self) -> usize {
        self.turn.queued.load(Ordering::SeqCst)
    }

    /// Takes no more, lets a running `gh` end within `deadline` and kills it then.
    pub(super) async fn close(&self, deadline: Duration) {
        self.closed.cancel();
        if tokio::time::timeout(deadline, self.turn.lock.lock()).await.is_err() {
            self.cut.cancel();
            // The process host bounds a kill, and the close does not return with the `gh` alive.
            drop(self.turn.lock.lock().await);
        }
    }

    /// `gh auth status`: whether it says it is signed in. A `gh` too old to say it in JSON is
    /// judged by how it ends, which one bad account of any host decides.
    pub(super) async fn signed_in(&self, root: &Path, wanted: StillWanted<'_>) -> Result<bool, Failed> {
        let status = ["auth".into(), "status".into()];
        let detailed = [status.as_slice(), &["--active".into(), "--json=hosts".into()]].concat();
        let ran = self.run(root, &detailed, None, wanted).await?;
        if ran.code == 0 {
            if let Some(said) = judge(&ran.stdout, self.host.as_deref()) {
                return said;
            }
        }
        Ok(self.run(root, &status, None, wanted).await?.code == 0)
    }

    /// The latest pull requests of the repository at `root`. A list over the cap is asked again
    /// for fewer, but not after `until`.
    pub(super) async fn of_repository(&self, root: &Path, until: Instant) -> Result<Vec<PullRequest>, Failed> {
        let kept = self.narrowed().get(root).copied();
        let first = match kept {
            Some((at, 0)) => at.saturating_sub(1),
            Some((at, _)) => at,
            None => 0,
        };
        let mut listed = Err(Failed::TooLarge);
        for (at, limit) in LIMITS.iter().enumerate().skip(first) {
            if at > first && Instant::now() >= until {
                break;
            }
            listed = self.list(root, &[format!("--limit={limit}").into()], until).await;
            if listed.as_ref().err() == Some(&Failed::TooLarge) {
                continue;
            }
            if listed.is_ok() {
                self.remember_limit(root, at, kept);
            }
            break;
        }
        listed
    }

    fn narrowed(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, (usize, u32)>> {
        self.narrowed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn remember_limit(&self, root: &Path, at: usize, kept: Option<(usize, u32)>) {
        let mut narrowed = self.narrowed();
        if at == 0 {
            narrowed.remove(root);
            return;
        }
        let left = match kept {
            Some((was, left)) if was == at && left > 0 => left - 1,
            _ => WIDER_AFTER,
        };
        narrowed.insert(root.to_owned(), (at, left));
    }

    /// The pull requests of `branch`, asked again as [`Gh::of_repository`] does. A name `gh`
    /// could read as anything else is refused.
    pub(super) async fn of_branch(&self, root: &Path, branch: &str, until: Instant) -> Result<Vec<PullRequest>, Failed> {
        if !valid_branch(branch) {
            return Err(Failed::Unavailable);
        }
        let head = OsString::from(format!("--head={branch}"));
        let mut listed = self.list(root, std::slice::from_ref(&head), until).await;
        for limit in BRANCH_LIMITS {
            if listed.as_ref().err() != Some(&Failed::TooLarge) || Instant::now() >= until {
                break;
            }
            listed = self.list(root, &[head.clone(), format!("--limit={limit}").into()], until).await;
        }
        listed
    }

    async fn list(&self, root: &Path, filter: &[OsString], until: Instant) -> Result<Vec<PullRequest>, Failed> {
        let mut args: Vec<OsString> = vec!["pr".into(), "list".into(), "--state=all".into()];
        args.extend_from_slice(filter);
        args.push(FIELDS.into());
        let ran = self.run(root, &args, Some(until), ALWAYS).await?;
        if ran.code != 0 {
            return Err(failure(&ran.stderr));
        }
        parse_list(&ran.stdout).ok_or(Failed::Malformed)
    }

    /// One `gh`, after the one before it, and none whose turn comes after `until` or once `wanted`
    /// says no. The wait for
    /// both together is bounded; a `gh` that was started goes on without the caller.
    async fn run(&self, root: &Path, args: &[OsString], until: Option<Instant>, wanted: StillWanted<'_>) -> Result<Ran, Failed> {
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
            let turn = self.turn.take().await;
            if self.closed.is_cancelled() {
                return Err(Failed::Unavailable);
            }
            if until.is_some_and(|until| Instant::now() >= until) {
                return Err(Failed::Late);
            }
            if !wanted() {
                return Err(Failed::Withdrawn);
            }
            let (answer, answered) = oneshot::channel();
            let run = Run { processes: self.processes.clone(), options, hard: self.limits.hard, cut: self.cut.clone() };
            tokio::spawn(run.finish(turn, answer));
            answered.await.unwrap_or(Err(Failed::Unavailable))
        };
        tokio::time::timeout(self.limits.wait, answered).await.unwrap_or(Err(Failed::TimedOut))
    }
}
