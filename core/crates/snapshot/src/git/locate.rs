//! Finding a git that is new enough, by the search rules of the Go host.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use fugue_platform::nofile;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use super::{within, Git, HostEnv};
use crate::error;

/// The oldest git release the engine accepts.
pub const MIN_GIT_VERSION: &str = "2.26";

const PROBE_LIMIT: Duration = Duration::from_secs(5);
const MAX_BANNER: u64 = 4 * 1024;

/// Whether a usable git is on the machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Availability {
    /// The program, when one was found.
    pub path: Option<PathBuf>,
    pub version: String,
    /// Why there is none.
    pub reason: String,
}

impl Availability {
    /// A program the caller already chose.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: Some(path.into()), ..Self::default() }
    }

    fn missing(reason: impl Into<String>) -> Self {
        Self { reason: reason.into(), ..Self::default() }
    }
}

/// Where to look. The defaults are those of the host's system.
#[derive(Debug, Clone)]
pub struct LocateOptions {
    pub macos: bool,
    /// The stub macOS ships, which only works with the command line tools installed.
    pub shim: PathBuf,
    pub toolchains: Vec<PathBuf>,
    pub dirs: Vec<PathBuf>,
}

impl Default for LocateOptions {
    fn default() -> Self {
        let paths = |all: &[&str]| all.iter().map(PathBuf::from).collect();
        Self {
            macos: cfg!(target_os = "macos"),
            shim: PathBuf::from("/usr/bin/git"),
            toolchains: paths(&[
                "/Library/Developer/CommandLineTools/usr/bin/git",
                "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
            ]),
            dirs: paths(&["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/usr/bin", "/bin"]),
        }
    }
}

fn candidates(options: &LocateOptions, env: &HostEnv) -> Vec<PathBuf> {
    let on_path = std::env::split_paths(&env.path).filter(|dir| dir.is_absolute()).map(|dir| dir.join("git")).find(|git| git.is_file());
    let mut all: Vec<PathBuf> = on_path.into_iter().chain(options.dirs.iter().map(|dir| dir.join("git"))).collect();
    if options.macos {
        all.push(options.shim.clone());
    }
    let mut seen = std::collections::HashSet::new();
    all.retain(|path| seen.insert(path.clone()));
    all
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

async fn banner(program: &Path, env: &HostEnv) -> error::Result<String> {
    let mut command = Command::from(nofile::command(program.as_os_str(), None));
    command.arg("--version").env_clear().env("PATH", &env.path).stdin(Stdio::null()).stdout(Stdio::piped());
    let mut running = Git::start_quiet(command)?;
    let mut out = Vec::new();
    let read = running.stdout()?.take(MAX_BANNER).read_to_end(&mut out).await;
    read.map_err(|err| error::io("read the git version", &err))?;
    running.finish().await?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// The numbers of `git version X.Y.Z...`.
pub(crate) fn version_of(banner: &str) -> Option<&str> {
    let rest = &banner[banner.find("git version ")? + "git version ".len()..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    let version = rest[..end].trim_matches('.');
    version.contains('.').then_some(version)
}

pub(crate) fn older(version: &str, than: &str) -> bool {
    let numbers = |v: &str| v.split('.').map_while(|part| part.parse::<u64>().ok()).collect::<Vec<_>>();
    let (mut a, mut b) = (numbers(version), numbers(than));
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a < b
}

/// The first candidate that answers and is new enough.
pub async fn locate(options: &LocateOptions, env: &HostEnv) -> Availability {
    let mut problem = None;
    for candidate in candidates(options, env) {
        if options.macos && same(&candidate, &options.shim) && !options.toolchains.iter().any(|path| path.is_file()) {
            problem = Some("macOS Command Line Tools are not installed (run `xcode-select --install`)".to_owned());
            continue;
        }
        if !candidate.is_file() {
            continue;
        }
        let Ok(banner) = within(PROBE_LIMIT, "git --version", banner(&candidate, env)).await else { continue };
        let Some(version) = version_of(&banner) else { continue };
        if older(version, MIN_GIT_VERSION) {
            problem = Some(format!("git {version} is older than the required {MIN_GIT_VERSION}"));
            continue;
        }
        return Availability { path: Some(candidate), version: version.to_owned(), reason: String::new() };
    }
    Availability::missing(problem.unwrap_or_else(|| "git was not found on PATH".to_owned()))
}
