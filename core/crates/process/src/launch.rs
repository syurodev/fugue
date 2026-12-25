//! Finding the program, and wrapping it in `systemd-run` when a user scope can be made.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::process::Command;

use crate::cgroup::unit_name;
use crate::env::Env;
use crate::error::Kind;
use crate::host::{ProbeKey, ProcessHost};
use crate::options::Options;

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// What is executed.
pub(crate) struct Launch {
    pub program: PathBuf,
    pub argv: Vec<OsString>,
    pub env: Env,
    /// The scope unit, when `program` is `systemd-run`.
    pub unit: Option<String>,
}

fn executable(path: &Path) -> Result<(), Error> {
    let meta = std::fs::metadata(path).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => Kind::BinaryNotFound.error(),
        io::ErrorKind::PermissionDenied => Kind::NotExecutable.error(),
        kind => Kind::StartFailed.because(kind),
    })?;
    if meta.is_dir() {
        return Err(Kind::NotExecutable.because("path is a directory"));
    }
    if meta.permissions().mode() & 0o111 == 0 {
        return Err(Kind::NotExecutable.because("file lacks executable bit"));
    }
    Ok(())
}

/// The file `program` names. A name with a slash is taken from `cwd` when relative; a bare name is
/// looked up in the absolute directories of `search_path`.
pub(crate) fn resolve(program: &OsStr, search_path: &OsStr, cwd: Option<&Path>) -> Result<PathBuf, Error> {
    if program.as_encoded_bytes().contains(&b'/') {
        let path = cwd.map_or_else(|| PathBuf::from(program), |cwd| cwd.join(program));
        executable(&path)?;
        return Ok(path);
    }
    std::env::split_paths(search_path)
        .filter(|dir| dir.is_absolute() && !program.is_empty())
        .map(|dir| dir.join(program))
        .find(|path| executable(path).is_ok())
        .ok_or_else(|| Kind::BinaryNotFound.error())
}

pub(crate) fn systemd_args(systemd_run: &Path, unit: &str, options: &Options) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![systemd_run.into()];
    args.extend(["--user", "--scope"].map(OsString::from));
    args.push(format!("--unit={unit}").into());
    args.push("--quiet".into());
    if !options.memory_max.is_empty() {
        args.push(format!("--property=MemoryMax={}", options.memory_max).into());
    }
    if options.cpu_weight > 0 {
        args.push(format!("--property=CPUWeight={}", options.cpu_weight).into());
    }
    args.push("--".into());
    args.extend(options.argv.iter().cloned());
    args
}

fn cgroup_v2_mounted(root: &Path) -> bool {
    root.join("cgroup.controllers").exists() || root.join("cgroup.procs").exists()
}

async fn run_probe(systemd_run: &Path, env: &Env) -> Option<bool> {
    let mut command = Command::new(systemd_run);
    command.args(["--user", "--scope", "--quiet", "--", "true"]).env_clear().envs(env.iter());
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    // A probe that does not answer says nothing and is not remembered.
    let status = tokio::time::timeout(PROBE_TIMEOUT, command.status()).await.ok()?;
    Some(status.is_ok_and(|status| status.success()))
}

/// Whether `systemd-run` can make a user scope here, asked once per launcher, cgroup root and
/// runtime directory.
pub(crate) async fn probe(host: &ProcessHost, systemd_run: &Path, cgroup_root: &Path, env: &Env) -> bool {
    let xdg_runtime_dir = env.get("XDG_RUNTIME_DIR").map(|value| value.to_string_lossy().into_owned()).unwrap_or_default();
    let key = ProbeKey { systemd_run: systemd_run.to_owned(), cgroup_root: cgroup_root.to_owned(), xdg_runtime_dir };
    if let Some(known) = host.probed(&key) {
        return known;
    }
    let usable = match resolve(systemd_run.as_os_str(), &host.0.search_path, None) {
        Ok(resolved) if cgroup_v2_mounted(cgroup_root) => run_probe(&resolved, env).await,
        _ => Some(false),
    };
    if let Some(usable) = usable {
        host.remember(key, usable);
    }
    usable == Some(true)
}

pub(crate) async fn prepare(host: &ProcessHost, options: &Options) -> Result<Launch, Error> {
    let Some(first) = options.argv.first() else {
        return Err(Error::new(Code::InvalidArgument, "process spawn requires at least one argv element"));
    };
    let program = resolve(first, &host.0.search_path, options.cwd.as_deref())?;
    let plain = Launch { program, argv: options.argv.clone(), env: options.env.clone(), unit: None };
    let xdg = options.xdg_runtime_dir.trim();
    if !options.paths.uses_procfs() || xdg.is_empty() {
        return Ok(plain);
    }
    // Containment is about to be attempted, so the unit must be nameable: fail before the probe
    // so that no launcher runs for a spawn that can never be contained.
    let unit = unit_name(&options.session_id).ok_or_else(|| {
        Error::new(Code::InvalidArgument, "process spawn requires an alphanumeric session id when a systemd scope is used")
    })?;
    let mut env = options.env.clone();
    env.set("XDG_RUNTIME_DIR", xdg);
    let systemd_run = options.paths.systemd_run();
    if !probe(host, systemd_run, options.paths.cgroup_root(), &env).await {
        return Ok(plain);
    }
    let resolved = resolve(systemd_run.as_os_str(), &host.0.search_path, None)?;
    let argv = systemd_args(&resolved, &unit, options);
    Ok(Launch { program: resolved, argv, env, unit: Some(unit) })
}
