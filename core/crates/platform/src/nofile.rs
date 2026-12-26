//! The open files a process may hold. macOS gives 256, which a host with its database, its clients
//! and the pipes of its vendors runs past. As the Go runtime does, the host raises its soft limit
//! when it starts, and starts every child with the one it was itself started with, so that no
//! program is handed a limit it does not expect.
//!
//! The limit of a child can only be set between `fork` and `exec`, which takes `unsafe`. So a host
//! that raised its limit starts a child through itself: [`command`] runs this program, and
//! [`launch`] there lowers the limit and becomes the child's program.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::OnceLock;

use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};

/// The first argument of this program when all it does is start a child.
pub const LAUNCH_ARG: &str = "__fugue-child";

/// What a shell answers for a program it could not start.
const EXIT_NOT_STARTED: u8 = 127;

/// `OPEN_MAX`, the soft limit that setrlimit(2) of macOS names as its most, whatever the hard one
/// says. Go reads `kern.maxfilesperproc`, which needs `unsafe` here.
#[cfg(target_os = "macos")]
const CEILING: Option<u64> = Some(10_240);
#[cfg(not(target_os = "macos"))]
const CEILING: Option<u64> = None;

struct Raised {
    launcher: PathBuf,
    before: u64,
}

/// Set once, by the host: the limit is of the whole process, and so is what its children get.
static RAISED: OnceLock<Raised> = OnceLock::new();

/// What [`raise`] changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub from: u64,
    pub to: u64,
}

/// The soft limit to ask for, `None` when there is nothing to gain. It is never lowered.
fn target(limit: &Rlimit, ceiling: Option<u64>) -> Option<u64> {
    let soft = limit.current?;
    let most = match (limit.maximum, ceiling) {
        (Some(hard), Some(ceiling)) => hard.min(ceiling),
        (hard, ceiling) => hard.or(ceiling)?,
    };
    (most > soft).then_some(most)
}

/// Raises the soft limit of this process to the hard one, or to what the system takes. `None` when
/// it was there already. Children are not given the old limit: the host calls [`raise_for_host`].
pub fn raise() -> io::Result<Option<Change>> {
    let limit = getrlimit(Resource::Nofile);
    let (Some(from), Some(to)) = (limit.current, target(&limit, CEILING)) else { return Ok(None) };
    setrlimit(Resource::Nofile, Rlimit { current: Some(to), ..limit })?;
    Ok(Some(Change { from, to }))
}

/// The image that is running. Linux has a name for it that also holds after an update replaced the
/// file.
fn this_program() -> io::Result<PathBuf> {
    if cfg!(any(target_os = "linux", target_os = "android")) {
        return Ok(PathBuf::from("/proc/self/exe"));
    }
    std::env::current_exe()
}

/// [`raise`] for the host, whose program calls [`launch`] first of all: from now on [`command`]
/// gives every child the limit of before.
pub fn raise_for_host() -> io::Result<Option<Change>> {
    // Found first: without it the limit stays, and the children with it.
    let launcher = this_program()?;
    let change = raise()?;
    if let Some(change) = change {
        // A second call has nothing to raise, so the first limit stays the one given back.
        let _ = RAISED.set(Raised { launcher, before: change.from });
    }
    Ok(change)
}

fn through(launcher: &Path, soft: u64, program: &OsStr, name: &OsStr) -> Command {
    let mut command = Command::new(launcher);
    command.arg(LAUNCH_ARG).arg(soft.to_string()).arg(program).arg(name);
    command
}

/// A command of `program`, which sees `name` as its own name, under the open file limit the host
/// was started with. Every child of the host is made here; arguments, environment, directory and
/// pipes are set on it as on any command. After [`raise_for_host`] a program that cannot be run is
/// not an error of the spawn: the child says so and exits with 127.
pub fn command(program: &OsStr, name: Option<&OsStr>) -> Command {
    made(RAISED.get(), program, name.unwrap_or(program))
}

/// Directly when nothing was raised, and also when the launcher is gone: an update can take the
/// file away (macOS has no name for the running image), and a child that starts under the raised
/// limit is better than no child.
fn made(raised: Option<&Raised>, program: &OsStr, name: &OsStr) -> Command {
    match raised.filter(|raised| raised.launcher.exists()) {
        Some(raised) => through(&raised.launcher, raised.before, program, name),
        None => {
            let mut command = Command::new(program);
            command.arg0(name);
            command
        }
    }
}

/// Becomes the child that `args`, those of [`command`], name, and does not return. `None` for any
/// other arguments; a code when the child could not be started.
pub fn launch(mut args: impl Iterator<Item = OsString>) -> Option<ExitCode> {
    if args.next()? != LAUNCH_ARG {
        return None;
    }
    let failed = exec(args);
    // The kind alone: an argument may hold anything.
    let _ = writeln!(io::stderr(), "fugue: a child could not be started: {}", failed.kind());
    Some(ExitCode::from(EXIT_NOT_STARTED))
}

/// Returns only why it failed.
fn exec(mut args: impl Iterator<Item = OsString>) -> io::Error {
    let soft = args.next().and_then(|soft| soft.to_str()?.parse().ok());
    let (Some(soft), Some(program), Some(name)) = (soft, args.next(), args.next()) else {
        return io::ErrorKind::InvalidInput.into();
    };
    let limit = getrlimit(Resource::Nofile);
    // As Go does, the child is started even if its limit cannot be set.
    let _ = setrlimit(Resource::Nofile, Rlimit { current: Some(soft), ..limit });
    Command::new(program).arg0(name).args(args).exec()
}

#[cfg(test)]
#[path = "tests/nofile.rs"]
mod tests;
