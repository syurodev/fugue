//! One child for one diagram, within a time limit and, on macOS, a memory limit (`child_process`).

use std::path::PathBuf;
use std::time::Duration;

use super::wire::{read_answer, write_request, Failure, Picture, Request, CHILD_ARGUMENT, MAX_SOURCE_BYTES};
use crate::child_process::{own_program, Running, Stop, Watch};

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
        Ok(Self::of(own_program()?))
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
        let mut bytes = Vec::new();
        write_request(&mut bytes, request).map_err(|_| Failure::Stopped)?;
        let mut asked = false;
        // One answer, and the child is done.
        let read = move |output: &mut std::process::ChildStdout| (!std::mem::replace(&mut asked, true)).then(|| read_answer(output));
        let child = Running::start(&self.program, &self.arguments, &["HOME"], read).map_err(|_| Failure::Stopped)?;
        let watch = self.watch.then_some(Watch { first: FIRST_LOOK, next: NEXT_LOOK, limit_kb: RESIDENT_LIMIT_KB });
        child.ask(bytes, self.time_limit, watch, &|| false).unwrap_or_else(|stop| {
            Err(match stop {
                Stop::TooSlow => Failure::TooSlow,
                Stop::TooMuchMemory => Failure::TooMuchMemory,
                Stop::Failed | Stop::Cancelled => Failure::Stopped,
            })
        })
    }
}
