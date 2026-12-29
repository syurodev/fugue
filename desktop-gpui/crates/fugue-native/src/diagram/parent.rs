//! Starting a child and taking its answer, within a time limit. A child that is late, too large or silent is killed
//! with SIGKILL and reaped.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use super::wire::{read_answer, write_request, Failure, Picture, Request, CHILD_ARGUMENT, MAX_SOURCE_BYTES};

const TIME_LIMIT: Duration = Duration::from_secs(2);
/// macOS: the resident size is looked at first after this long, so that an ordinary diagram starts no `ps`.
const FIRST_LOOK: Duration = Duration::from_millis(100);
const NEXT_LOOK: Duration = Duration::from_millis(50);
pub(super) const RESIDENT_LIMIT_KB: u64 = 256 * 1024;

/// Draws diagrams with one program.
#[derive(Debug, Clone)]
pub struct Renderer {
    pub(super) program: PathBuf,
    pub(super) arguments: Vec<String>,
    pub(super) time_limit: Duration,
    /// Whether the parent watches the child's memory, where no limit of the child holds.
    pub(super) watch: bool,
}

impl Renderer {
    /// The running program itself; to be made at the start, before an upgrade can replace the file.
    pub fn own_program() -> std::io::Result<Self> {
        // Linux: the running image, also after its file was replaced.
        let program = if cfg!(target_os = "linux") { PathBuf::from("/proc/self/exe") } else { std::env::current_exe()? };
        Ok(Self::of(program))
    }

    /// Draws with `program`, which takes [`CHILD_ARGUMENT`].
    pub fn of(program: PathBuf) -> Self {
        Self { program, arguments: vec![CHILD_ARGUMENT.into()], time_limit: TIME_LIMIT, watch: cfg!(target_os = "macos") }
    }

    /// Blocks until there is an answer: to be called off the UI thread.
    pub fn draw(&self, request: &Request) -> Result<Picture, Failure> {
        if request.source.len() > MAX_SOURCE_BYTES {
            return Err(Failure::TooLarge);
        }
        let mut command = Command::new(&self.program);
        command.args(&self.arguments).env_clear().current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        if let Some(home) = std::env::var_os("HOME") {
            command.env("HOME", home);
        }
        let mut child = command.spawn().map_err(|_| Failure::Stopped)?;
        let answer = self.talk(&mut child, request);
        // Whatever happened, nothing of it stays.
        let _ = child.kill();
        let _ = child.wait();
        answer
    }

    fn talk(&self, child: &mut Child, request: &Request) -> Result<Picture, Failure> {
        let (Some(mut input), Some(mut output)) = (child.stdin.take(), child.stdout.take()) else { return Err(Failure::Stopped) };
        let (done, answered) = mpsc::channel();
        let request = request.clone();
        std::thread::Builder::new()
            .name("diagram".into())
            .spawn(move || {
                let sent = write_request(&mut input, &request).and_then(|()| input.flush());
                let answer = sent.map_err(|_| Failure::Stopped).and_then(|()| read_answer(&mut output));
                // The input is closed only now: a child whose input ends stops.
                drop(input);
                let _ = done.send(answer);
            })
            .map_err(|_| Failure::Stopped)?;
        let started = Instant::now();
        let mut look = FIRST_LOOK;
        loop {
            let left = self.time_limit.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(Failure::TooSlow);
            }
            let wait = if self.watch { left.min(look) } else { left };
            match answered.recv_timeout(wait) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Disconnected) => return Err(Failure::Stopped),
                Err(RecvTimeoutError::Timeout) if self.watch && wait == look => {
                    look = NEXT_LOOK;
                    // A size that cannot be read ends the child too.
                    if resident_kb(child.id()).is_none_or(|kb| kb > RESIDENT_LIMIT_KB) {
                        // It may have answered and ended in the meantime.
                        return answered.try_recv().unwrap_or(Err(Failure::TooMuchMemory));
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// The longest `ps` is waited for.
const PS_LIMIT: Duration = Duration::from_millis(200);

/// The resident size of a process, asked of `ps`; `None` also when it does not answer.
pub(super) fn resident_kb(process: u32) -> Option<u64> {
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
