//! The PATH the host runs with, ported from `desktop/src/main/loginShellPath.ts`. An app started from a launcher
//! gets a PATH without what the user's shell adds (`~/.local/bin`), so the host cannot find `claude`, `codex`,
//! `agy` or `gh`. The login shell is asked for its PATH once (3 s timeout, 1 MiB output cap, no stdin), and the
//! answer is merged with the inherited PATH and a few well-known directories. The value is never logged.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_OUTPUT: usize = 1024 * 1024;
const DARWIN_SHELL: &str = "/bin/zsh";
const LINUX_SHELL: &str = "/bin/sh";

/// Directories that commonly hold the vendor CLIs and `gh`, in lookup order.
pub fn well_known_dirs(linux: bool, home: &str) -> Vec<String> {
    let local = format!("{home}/.local/bin");
    if linux {
        vec![local, "/usr/local/bin".into(), "/snap/bin".into(), format!("{home}/.npm-global/bin"), "/home/linuxbrew/.linuxbrew/bin".into()]
    } else {
        vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into(), local]
    }
}

/// `$SHELL` when it is an absolute path, else `/bin/sh` on Linux and `/bin/zsh` elsewhere.
pub fn pick_shell(shell_env: Option<&str>, linux: bool) -> String {
    match shell_env {
        Some(s) if s.starts_with('/') && !s.contains('\0') => s.to_owned(),
        _ if linux => LINUX_SHELL.to_owned(),
        _ => DARWIN_SHELL.to_owned(),
    }
}

/// The `-c` script that prints PATH between two sentinels.
pub fn build_path_script(shell: &str, open: &str, close: &str) -> String {
    if shell.rsplit('/').next() == Some("fish") {
        // fish keeps PATH as a list and has no ${VAR} expansion.
        return format!("printf '%s' {open}(string join : $PATH){close}");
    }
    format!("printf '%s' \"{open}${{PATH}}{close}\"")
}

/// The text between the sentinels, or `None` when they are not both present.
pub fn parse_sentinel_output<'a>(output: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let from = output.find(open)? + open.len();
    let len = output[from..].find(close)?;
    Some(&output[from..from + len])
}

fn is_safe_dir(entry: &str) -> bool {
    !entry.is_empty() && entry.starts_with('/') && !entry.contains(['\0', '\n', '\r'])
}

/// Joins PATH lists, dropping empty, relative (including `.`), NUL- or newline-bearing entries and duplicates;
/// the first occurrence wins.
pub fn merge_path_lists(lists: &[Vec<String>]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for entry in lists.iter().flatten() {
        if is_safe_dir(entry) && seen.insert(entry.as_str()) {
            out.push(entry.clone());
        }
    }
    out
}

fn split_path(value: Option<&str>) -> Vec<String> {
    value.filter(|v| !v.is_empty()).map(|v| v.split(':').map(str::to_owned).collect()).unwrap_or_default()
}

/// What the PATH rule needs from the machine.
pub struct PathDeps<'a> {
    pub linux: bool,
    pub shell_env: Option<&'a str>,
    pub inherited: Option<&'a str>,
    pub home: &'a str,
    /// Runs the shell with these args and returns its stdout, or `None` on timeout, failure or too much output.
    pub run_shell: &'a dyn Fn(&str, &[String]) -> Option<String>,
    pub dir_exists: &'a dyn Fn(&str) -> bool,
}

/// Login-shell PATH, then the inherited PATH, then the well-known directories that exist. Any failure of the
/// shell falls back to the inherited PATH.
pub fn resolve_with(deps: &PathDeps<'_>) -> Option<String> {
    let shell = pick_shell(deps.shell_env, deps.linux);
    let token = uuid::Uuid::new_v4().simple().to_string();
    let (open, close) = (format!("__FUGUE_PATH_{token}_BEGIN__"), format!("__FUGUE_PATH_{token}_END__"));
    let args = vec!["-l".to_owned(), "-i".to_owned(), "-c".to_owned(), build_path_script(&shell, &open, &close)];
    let from_shell = (deps.run_shell)(&shell, &args)
        .and_then(|out| parse_sentinel_output(&out, &open, &close).map(|v| split_path(Some(v))))
        .unwrap_or_default();
    let known: Vec<String> =
        well_known_dirs(deps.linux, deps.home).into_iter().filter(|d| is_safe_dir(d) && (deps.dir_exists)(d)).collect();
    let merged = merge_path_lists(&[from_shell, split_path(deps.inherited), known]);
    if merged.is_empty() {
        deps.inherited.map(str::to_owned)
    } else {
        Some(merged.join(":"))
    }
}

/// How long output already written by an exited shell may take to arrive through the pipe.
const DRAIN_GRACE: Duration = Duration::from_millis(250);

/// Runs `file args` with no shell string and no stdin, in its own process group so a timeout kills what the rc
/// files started. Stdout is capped at 1 MiB. `None` on timeout, spawn failure, a non-zero exit or too much output.
/// The answer is what the shell had written when it exited: a background child of an rc file that keeps the pipe
/// open never makes the call wait for end of file (its reader thread is left behind).
fn run_shell(file: &str, args: &[String]) -> Option<String> {
    let mut child =
        Command::new(file).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let buffer = Arc::new(Mutex::new((Vec::<u8>::new(), false)));
    let sink = Arc::clone(&buffer);
    let (eof_tx, eof) = std::sync::mpsc::channel::<()>();
    let spawned = std::thread::Builder::new().name("login-shell-out".into()).spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = stdout.read(&mut chunk) {
            let Ok(mut guard) = sink.lock() else { break };
            if n == 0 {
                break;
            }
            guard.0.extend_from_slice(&chunk[..n]);
            if guard.0.len() > MAX_OUTPUT {
                guard.1 = true;
                break;
            }
        }
        let _ = eof_tx.send(());
    });
    let kill = |child: &mut std::process::Child| {
        if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    if spawned.is_err() {
        kill(&mut child);
        return None;
    }
    let deadline = Instant::now() + LOGIN_SHELL_TIMEOUT;
    let status = loop {
        if buffer.lock().map(|g| g.1).unwrap_or(true) || Instant::now() >= deadline {
            kill(&mut child);
            return None;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                kill(&mut child);
                return None;
            }
        }
    };
    // The shell is gone. What it wrote is in the pipe; wait for end of file only briefly, never for a daemon.
    let _ = eof.recv_timeout(DRAIN_GRACE.min(deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(10))));
    let (bytes, too_big) = buffer.lock().ok().map(|g| (g.0.clone(), g.1))?;
    if !status.success() || too_big {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// A terminal launch inherits the shell's PATH already, and an interactive login shell would stop on SIGTTIN in
/// its own process group, so the probe is skipped when there is a controlling terminal.
fn has_controlling_tty() -> bool {
    std::fs::OpenOptions::new().read(true).open("/dev/tty").is_ok()
}

/// The PATH for the host on this machine. The login shell is asked once per process; the answer is cached.
pub fn resolve_host_path() -> Option<OsString> {
    static CACHE: OnceLock<Option<OsString>> = OnceLock::new();
    CACHE.get_or_init(compute_host_path).clone()
}

fn compute_host_path() -> Option<OsString> {
    let env = |k: &str| std::env::var(k).ok();
    let (shell, inherited, home) = (env("SHELL"), env("PATH"), env("HOME").unwrap_or_default());
    let dir_exists = |d: &str| Path::new(d).is_dir();
    let deps = PathDeps {
        linux: cfg!(target_os = "linux"),
        shell_env: shell.as_deref(),
        inherited: inherited.as_deref(),
        home: &home,
        run_shell: &run_shell,
        dir_exists: &dir_exists,
    };
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return inherited.map(OsString::from);
    }
    if has_controlling_tty() {
        return inherited.map(OsString::from);
    }
    resolve_with(&deps).map(OsString::from)
}

#[cfg(test)]
#[path = "login_path_tests.rs"]
mod tests;
