//! Finding the program, and wrapping it in `systemd-run` when a user scope can be made.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::{children, nofile};
use tokio::process::Command;

use crate::cgroup::unit_name;
use crate::env::Env;
use crate::error::Kind;
use crate::host::{ProbeKey, ProcessHost};
use crate::options::Options;

pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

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
        // The child has its own working directory, which a relative path would be taken from again.
        let path = std::path::absolute(path).map_err(|err| Kind::BinaryNotFound.because(err.kind()))?;
        executable(&path)?;
        return Ok(path);
    }
    std::env::split_paths(search_path)
        .filter(|dir| dir.is_absolute() && !program.is_empty())
        .map(|dir| dir.join(program))
        .find(|path| executable(path).is_ok())
        .ok_or_else(|| Kind::BinaryNotFound.error())
}

/// How `systemd-run` treats `$` in the command it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Expansion {
    /// Newer ones: `--expand-environment=no` keeps every argument as it is.
    Refused,
    /// Ones without the option that expand all the same: `$$` stands for `$`.
    Escaped,
    /// Ones without the option that expand nothing.
    None,
}

const NO_EXPAND: &str = "--expand-environment=no";

fn escaped(argument: &OsStr) -> OsString {
    let mut bytes = Vec::with_capacity(argument.len());
    for &byte in argument.as_bytes() {
        bytes.push(byte);
        if byte == b'$' {
            bytes.push(byte);
        }
    }
    OsString::from_vec(bytes)
}

pub(crate) fn systemd_args(systemd_run: &Path, unit: &str, expansion: Expansion, program: &Path, options: &Options) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![systemd_run.into()];
    args.extend(["--user", "--scope"].map(OsString::from));
    args.push(format!("--unit={unit}").into());
    args.push("--quiet".into());
    // A unit that failed, out of memory for one, must not block the next spawn of the session.
    args.push("--collect".into());
    if expansion == Expansion::Refused {
        args.push(NO_EXPAND.into());
    }
    if !options.memory_max.is_empty() {
        args.push(format!("--property=MemoryMax={}", options.memory_max).into());
    }
    if options.cpu_weight > 0 {
        args.push(format!("--property=CPUWeight={}", options.cpu_weight).into());
    }
    args.push("--".into());
    // The file that was checked, not a name systemd-run would look up again.
    let command = std::iter::once(program.as_os_str()).chain(options.argv.iter().skip(1).map(OsString::as_os_str));
    args.extend(command.map(|argument| if expansion == Expansion::Escaped { escaped(argument) } else { argument.to_owned() }));
    args
}

fn cgroup_v2_mounted(root: &Path) -> bool {
    root.join("cgroup.controllers").exists() || root.join("cgroup.procs").exists()
}

/// Runs `systemd-run` on a small command. `None` is no answer; `Some(None)` a failure.
async fn run_probe(systemd_run: &Path, env: &Env, rest: &[&str], limit: Duration) -> Option<Option<Vec<u8>>> {
    let mut command = Command::from(nofile::command(systemd_run.as_os_str(), None));
    command.args(["--user", "--scope", "--quiet", "--collect"]).args(rest).env_clear().envs(env.iter());
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let child = children::spawn(&mut command).ok()?;
    let output = tokio::time::timeout(limit, child.wait_with_output()).await.ok()?;
    Some(output.ok().filter(|output| output.status.success()).map(|output| output.stdout))
}

async fn ask(systemd_run: &Path, env: &Env, limit: Duration) -> Option<Expansion> {
    if run_probe(systemd_run, env, &[NO_EXPAND, "--", "true"], limit).await?.is_some() {
        return Some(Expansion::Refused);
    }
    // Whether it expands is asked, not guessed from a version.
    let printed = run_probe(systemd_run, env, &["--", "/bin/echo", "$$"], limit).await??;
    match printed.trim_ascii() {
        b"$" => Some(Expansion::Escaped),
        b"$$" => Some(Expansion::None),
        _ => None,
    }
}

/// Whether `systemd-run` can make a user scope here, and how it treats `$`. Only an answer that
/// it can is remembered, per launcher, cgroup root and runtime directory.
pub(crate) async fn probe(host: &ProcessHost, systemd_run: &Path, cgroup_root: &Path, env: &Env) -> Option<Expansion> {
    let xdg_runtime_dir = env.get("XDG_RUNTIME_DIR").map(|value| value.to_string_lossy().into_owned()).unwrap_or_default();
    let key = ProbeKey { systemd_run: systemd_run.to_owned(), cgroup_root: cgroup_root.to_owned(), xdg_runtime_dir };
    if let Some(known) = host.probed(&key) {
        return Some(known);
    }
    let resolved = resolve(systemd_run.as_os_str(), &host.0.search_path, None).ok()?;
    if !cgroup_v2_mounted(cgroup_root) {
        return None;
    }
    let answer = ask(&resolved, env, host.0.limits.probe).await?;
    host.remember(key, answer);
    Some(answer)
}

/// The launcher's look at the program ([`nofile::check_image`]), off the async threads. Before any
/// spawn: in a scope `systemd-run` starts the program, and what it makes of one that cannot run
/// reads as the program's answer. On macOS a direct spawn also gives what is no program to the shell.
async fn look_at(program: &Path, cwd: Option<&Path>) -> Result<(), Error> {
    let (program, cwd) = (program.to_path_buf(), cwd.map(Path::to_path_buf));
    let looked = tokio::task::spawn_blocking(move || nofile::check_image(&program, cwd.as_deref())).await;
    let looked = looked.map_err(|_| Kind::StartFailed.because("the program was not looked at"))?;
    looked.map_err(|why| Kind::StartFailed.because(why.kind()))
}

pub(crate) async fn prepare(host: &ProcessHost, options: &Options) -> Result<Launch, Error> {
    let Some(first) = options.argv.first() else {
        return Err(Error::new(Code::InvalidArgument, "process spawn requires at least one argv element"));
    };
    let program = resolve(first, &host.0.search_path, options.cwd.as_deref())?;
    look_at(&program, options.cwd.as_deref()).await?;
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
    let Some(expansion) = probe(host, systemd_run, options.paths.cgroup_root(), &env).await else {
        return Ok(plain);
    };
    let resolved = resolve(systemd_run.as_os_str(), &host.0.search_path, None)?;
    // A relative path is resolved from the host's directory and run from the child's.
    let program = std::path::absolute(&plain.program).map_err(|err| Kind::StartFailed.because(err.kind()))?;
    let argv = systemd_args(&resolved, &unit, expansion, &program, options);
    Ok(Launch { program: resolved, argv, env, unit: Some(unit) })
}
