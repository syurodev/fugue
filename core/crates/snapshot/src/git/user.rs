//! The two files of the user's own configuration that change what a snapshot holds: the global
//! ignore file and the global attributes file. Only their names are read; no other setting of the
//! user's reaches a command that touches a work tree.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use fugue_platform::nofile;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use super::{within, Git, HostEnv};
use crate::error;

/// The bound of the answer.
const MAX_ANSWER: u64 = 64 * 1024;

async fn configured(program: &Path, env: &HostEnv) -> error::Result<Vec<u8>> {
    let mut command = Command::from(nofile::command(program.as_os_str(), None));
    command.args(["config", "--includes", "-z", "--type=path", "--get-regexp", "^core\\.(excludesfile|attributesfile)$"]);
    command.current_dir("/").env_clear().env("PATH", &env.path).env("GIT_CONFIG_NOSYSTEM", "1").env("LC_ALL", "C");
    if let Some(home) = &env.home {
        command.env("HOME", home);
    }
    if let Some(xdg) = &env.xdg_config_home {
        command.env("XDG_CONFIG_HOME", xdg);
    }
    // The user's configuration may send a trace to a file; this question is not the user's command.
    for name in ["GIT_TRACE2", "GIT_TRACE2_EVENT", "GIT_TRACE2_PERF"] {
        command.env(name, "0");
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    let mut running = Git::start_quiet(command)?;
    let mut answer = Vec::new();
    let read = running.stdout()?.take(MAX_ANSWER).read_to_end(&mut answer).await;
    read.map_err(|err| error::io("read the git configuration", &err))?;
    // Exit 1 means that neither is set.
    let _ = running.finish().await;
    Ok(answer)
}

/// A file git may be given as rules: a missing one is fine, a FIFO or a device would hold it. It
/// reads the file system.
pub(crate) fn harmless(path: PathBuf) -> PathBuf {
    match std::fs::metadata(&path) {
        Ok(meta) if !meta.is_file() => PathBuf::from("/dev/null"),
        _ => path,
    }
}

/// The global ignore and attributes files, as the user's own configuration names them, included
/// files too; a condition on a repository holds for none here. A configuration that cannot be read
/// in time counts as one that sets neither. The files are as named: [`harmless`] looks at them.
pub(crate) async fn user_files(program: &Path, env: &HostEnv, limit: Duration) -> (PathBuf, PathBuf) {
    let fallback = env.xdg_config_home.clone().or_else(|| env.home.as_ref().map(|home| home.join(".config")));
    let default = |name: &str| fallback.as_ref().map_or_else(|| PathBuf::from("/dev/null"), |dir| dir.join("git").join(name));
    let (mut excludes, mut attributes) = (default("ignore"), default("attributes"));
    let answer = within(limit, "git config", configured(program, env)).await.unwrap_or_default();
    for entry in answer.split(|b| *b == 0) {
        let Some(at) = entry.iter().position(|b| *b == b'\n') else { continue };
        let value = PathBuf::from(OsString::from_vec(entry[at + 1..].to_vec()));
        if value.as_os_str().is_empty() {
            continue;
        }
        match &entry[..at] {
            b"core.excludesfile" => excludes = value,
            b"core.attributesfile" => attributes = value,
            _ => {}
        }
    }
    (excludes, attributes)
}
