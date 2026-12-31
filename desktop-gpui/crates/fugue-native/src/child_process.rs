//! A child of the app that is asked and answers, within a time limit and a memory limit. It is used by the diagrams
//! (`diagram`, one child a request) and the colours of files (`colour`, one child kept for the next request).
//!
//! The pipes have threads of their own, so that the thread that waits can end the child at any moment: also when the
//! child takes no more input or its answer fills the pipe. Dropping a [`Running`] kills and reaps the child.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How often a waiting parent asks whether it still waits.
const TICK: Duration = Duration::from_millis(20);

/// The running program itself; to be asked at the start, before an upgrade can replace the file.
pub(crate) fn own_program() -> io::Result<PathBuf> {
    // Linux: the running image, also after its file was replaced.
    if cfg!(target_os = "linux") {
        Ok(PathBuf::from("/proc/self/exe"))
    } else {
        std::env::current_exe()
    }
}

/// Why there is no answer. The child of a [`Running`] that said so is of no more use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    TooSlow,
    TooMuchMemory,
    Failed,
    /// The caller no longer wants the answer.
    Cancelled,
}

/// A look at the child's resident size while it is waited for: the first after `first`, then every `next`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Watch {
    pub(crate) first: Duration,
    pub(crate) next: Duration,
    pub(crate) limit_kb: u64,
}

pub(crate) struct Running<T> {
    child: Child,
    ask: Sender<Vec<u8>>,
    answers: Receiver<T>,
}

impl<T: Send + 'static> Running<T> {
    /// Starts `program` with an empty environment but what `keep` names, in `/`, with no error output. `read` takes
    /// one answer from its output, on a thread of its own, and says `None` when there is no more.
    pub(crate) fn start(
        program: &PathBuf,
        arguments: &[String],
        keep: &[&str],
        mut read: impl FnMut(&mut ChildStdout) -> Option<T> + Send + 'static,
    ) -> io::Result<Self> {
        let mut command = Command::new(program);
        command.args(arguments).env_clear().current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        for name in keep {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let mut child = command.spawn()?;
        let (ask, asked) = mpsc::channel::<Vec<u8>>();
        let (answer, answers) = mpsc::channel();
        let (input, output) = (child.stdin.take(), child.stdout.take());
        // Held from here on, so that a thread that cannot start leaves no child.
        let running = Self { child, ask, answers };
        let (Some(mut input), Some(mut output)) = (input, output) else { return Err(io::ErrorKind::BrokenPipe.into()) };
        let thread = || std::thread::Builder::new().name("child-pipe".into());
        // The input stays open for as long as `ask` does: a child whose input ends stops.
        thread().spawn(move || {
            for bytes in asked {
                if input.write_all(&bytes).and_then(|()| input.flush()).is_err() {
                    break;
                }
            }
        })?;
        thread().spawn(move || {
            while let Some(read) = read(&mut output) {
                if answer.send(read).is_err() {
                    break;
                }
            }
        })?;
        Ok(running)
    }

    /// Sends `request` and blocks for the answer: to be called off the UI thread.
    pub(crate) fn ask(
        &self,
        request: Vec<u8>,
        time_limit: Duration,
        watch: Option<Watch>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<T, Stop> {
        self.ask.send(request).map_err(|_| Stop::Failed)?;
        let started = Instant::now();
        let mut look_at = watch.map(|watch| watch.first);
        loop {
            let waited = started.elapsed();
            let mut wait = time_limit.saturating_sub(waited);
            if wait.is_zero() {
                return Err(Stop::TooSlow);
            }
            if let Some(look_at) = look_at {
                wait = wait.min(look_at.saturating_sub(waited));
            }
            match self.answers.recv_timeout(wait.min(TICK)) {
                Ok(answer) => return Ok(answer),
                Err(RecvTimeoutError::Disconnected) => return Err(Stop::Failed),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if cancelled() {
                return Err(Stop::Cancelled);
            }
            if let Some(watch) = watch.filter(|_| look_at.is_some_and(|at| started.elapsed() >= at)) {
                look_at = Some(started.elapsed() + watch.next);
                if too_much(resident_kb(self.child.id()), watch.limit_kb) {
                    // It may have answered and ended in the meantime.
                    return self.answers.try_recv().map_err(|_| Stop::TooMuchMemory);
                }
            }
        }
    }
}

impl<T> Drop for Running<T> {
    fn drop(&mut self) {
        // Whatever happened, nothing of it stays.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Whether a child of this size is past `limit_kb`. A size that cannot be read ends the child on macOS, where nothing
/// else bounds its memory but the time; on Linux it is no proof of too much, and the child's own limits still hold.
fn too_much(size_kb: Option<u64>, limit_kb: u64) -> bool {
    size_kb.map_or(!cfg!(target_os = "linux"), |kb| kb > limit_kb)
}

/// The resident size of a process; `None` also when it cannot be read, as for one that has ended.
#[cfg(target_os = "linux")]
pub(crate) fn resident_kb(process: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{process}/status")).ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix("VmRSS:"))?;
    line.split_whitespace().next()?.parse().ok()
}

/// The longest `ps` is waited for.
#[cfg(not(target_os = "linux"))]
const PS_LIMIT: Duration = Duration::from_millis(200);

/// The resident size of a process; `None` also when it cannot be read. On macOS it leaves out what is compressed or
/// swapped out, so there the time limit is what bounds a child that grows.
#[cfg(not(target_os = "linux"))]
pub(crate) fn resident_kb(process: u32) -> Option<u64> {
    use std::io::Read as _;

    let mut command = Command::new("/bin/ps");
    command.args(["-o", "rss=", "-p", &process.to_string()]).env_clear();
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut ps = command.spawn().ok()?;
    let asked = Instant::now();
    let ended = loop {
        match ps.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if asked.elapsed() < PS_LIMIT => std::thread::sleep(Duration::from_millis(2)),
            _ => {
                let _ = ps.kill();
                let _ = ps.wait();
                return None;
            }
        }
    };
    let mut answer = String::new();
    // One short line.
    ps.stdout.take()?.take(64).read_to_string(&mut answer).ok()?;
    ended.then(|| answer.trim().parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_that_cannot_be_read_is_too_much_only_where_nothing_else_bounds_the_child() {
        assert!(too_much(Some(2), 1) && !too_much(Some(1), 1));
        assert_eq!(too_much(None, 1), !cfg!(target_os = "linux"));
    }
}
