//! The child that reads and colours the files of the Code slot (FUG-714): the app's own program with
//! [`COLOUR_CHILD_ARGUMENT`]. A file is another party's text and the grammars are C code: one text can take gigabytes
//! without asking the time, so it is read where it can be killed.
//!
//! There is one child, started at the first file and kept for the next, and ended after [`REST`] without one, at
//! [`Colourer::stop`] and with the app: it exits when its input ends, also in the middle of a file. It is given no
//! environment, `/` as its directory and nowhere to write but its output; nothing of a file is logged. A file that
//! is not answered within [`TIME_LIMIT`], or that makes the child grow past its bound, ends the child.
//!
//! Requests and answers are frames of a length and so many bytes; what is in them is the caller's.

use std::io::{self, Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::process::{ChildStdout, ExitCode};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::process::{setrlimit, Resource, Rlimit};

use crate::child_process::{own_program, Running, Stop, Watch};

pub const COLOUR_CHILD_ARGUMENT: &str = "--colour-child";

const TIME_LIMIT: Duration = Duration::from_secs(2);
const REST: Duration = Duration::from_secs(60);
const LOOK: Duration = Duration::from_millis(100);
/// A read younger than this is not ended for a newer text: a file written several times a second would otherwise kill
/// and start a child at each write, and have colours only once it rests. Most files are read sooner than this.
const GRACE: Duration = Duration::from_millis(300);
const RESIDENT_LIMIT_KB: u64 = 768 * 1024;
/// Linux: all the child may have mapped, also what `ps` does not count. macOS would not enforce it.
const ADDRESS_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const OPEN_FILES: u64 = 32;
/// The child's parse walks a nested text by calling itself.
const STACK: usize = 64 * 1024 * 1024;
const MAX_REQUEST: usize = 1024 * 1024;
const MAX_ANSWER: usize = 16 * 1024 * 1024;

/// Why a file has no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColourStop {
    TooSlow,
    TooMuchMemory,
    Failed,
}

/// Takes the answer; `false` for one that cannot be right, which ends the child.
pub type ColourAnswer = Box<dyn FnOnce(Result<Vec<u8>, ColourStop>) -> bool + Send>;
/// The request, what takes its answer and the flag that says it is no longer wanted, made when its turn has come; none
/// when it already is not.
pub type ColourJob = Box<dyn FnOnce() -> Option<(Vec<u8>, ColourAnswer, Arc<AtomicBool>)> + Send>;

enum Message {
    /// A job, and the number of the stops before it.
    Job(u64, ColourJob),
    Stop,
}

#[derive(Clone)]
struct Program {
    path: PathBuf,
    arguments: Vec<String>,
    time_limit: Duration,
    limit_kb: u64,
    rest: Duration,
    grace: Duration,
}

pub struct Colourer {
    jobs: Sender<Message>,
    stops: Arc<AtomicU64>,
}

impl Colourer {
    /// With the running program itself; to be made at the start, before an upgrade can replace the file.
    pub fn own_program() -> io::Result<Self> {
        let arguments = vec![COLOUR_CHILD_ARGUMENT.into()];
        let path = own_program()?;
        Self::of(Program { path, arguments, time_limit: TIME_LIMIT, limit_kb: RESIDENT_LIMIT_KB, rest: REST, grace: GRACE })
    }

    fn of(program: Program) -> io::Result<Self> {
        let (jobs, next) = channel();
        let stops = Arc::new(AtomicU64::new(0));
        let seen = stops.clone();
        std::thread::Builder::new().name("colours".into()).spawn(move || serve(&program, &next, &seen))?;
        Ok(Self { jobs, stops })
    }

    /// Does `job` in its turn.
    pub fn ask(&self, job: ColourJob) {
        let _ = self.jobs.send(Message::Job(self.stops.load(Ordering::SeqCst), job));
    }

    /// Drops the jobs that wait and ends the child: none of them is answered.
    pub fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
        let _ = self.jobs.send(Message::Stop);
    }
}

/// The life of the thread that owns the child.
fn serve(program: &Program, jobs: &Receiver<Message>, stops: &AtomicU64) {
    let mut child = None;
    loop {
        match jobs.recv_timeout(program.rest) {
            Ok(Message::Job(before, job)) if before == stops.load(Ordering::SeqCst) => {
                let cancelled = || before != stops.load(Ordering::SeqCst);
                // A job that panics is that file's loss, not the next one's.
                if catch_unwind(AssertUnwindSafe(|| one(program, &mut child, job, &cancelled))).is_err() {
                    child = None;
                }
            }
            Ok(Message::Job(..)) => {}
            Ok(Message::Stop) | Err(RecvTimeoutError::Timeout) => child = None,
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn one(program: &Program, child: &mut Option<Running<Vec<u8>>>, job: ColourJob, cancelled: &dyn Fn() -> bool) {
    let Some((request, answer, dropped)) = job() else { return };
    // A long read for a text nobody shows any more is ended, so that the next one does not wait for it.
    let since = Instant::now();
    let unwanted = || dropped.load(Ordering::Relaxed) && since.elapsed() >= program.grace;
    let result = asked(program, child, &request, &|| cancelled() || unwanted());
    let stop = match result {
        Ok(bytes) => {
            if !answer(Ok(bytes)) {
                *child = None;
            }
            return;
        }
        Err(stop) => stop,
    };
    *child = None;
    answer_stop(stop, answer);
}

fn answer_stop(stop: Stop, answer: ColourAnswer) {
    let stop = match stop {
        Stop::TooSlow => ColourStop::TooSlow,
        Stop::TooMuchMemory => ColourStop::TooMuchMemory,
        Stop::Failed => ColourStop::Failed,
        // The one who stopped it wants no answer.
        Stop::Cancelled => return,
    };
    answer(Err(stop));
}

fn asked(program: &Program, child: &mut Option<Running<Vec<u8>>>, request: &[u8], cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, Stop> {
    let mut framed = Vec::with_capacity(request.len() + 4);
    write_frame(&mut framed, request).map_err(|_| Stop::Failed)?;
    if child.is_some() {
        match sent(program, child, framed.clone(), cancelled) {
            // The child kept from an earlier file may have been ended while it was at rest: once more, with a new one.
            Err(Stop::Failed) => *child = None,
            result => return result,
        }
    }
    sent(program, child, framed, cancelled)
}

/// Asks the child, which is started if there is none.
fn sent(program: &Program, child: &mut Option<Running<Vec<u8>>>, framed: Vec<u8>, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, Stop> {
    if child.is_none() {
        let read = |output: &mut ChildStdout| read_frame(output, MAX_ANSWER).ok();
        *child = Some(Running::start(&program.path, &program.arguments, &[], read).map_err(|_| Stop::Failed)?);
    }
    let watch = Watch { first: LOOK, next: LOOK, limit_kb: program.limit_kb };
    child.as_ref().ok_or(Stop::Failed)?.ask(framed, program.time_limit, Some(watch), cancelled)
}

fn write_frame(to: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let length = u32::try_from(bytes.len()).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    to.write_all(&length.to_le_bytes())?;
    to.write_all(bytes)?;
    to.flush()
}

fn read_frame(from: &mut impl Read, most: usize) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > most {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn limit(resource: Resource, value: u64) -> bool {
    setrlimit(resource, Rlimit { current: Some(value), maximum: Some(value) }).is_ok()
}

/// The whole life of the child: `answer` is given each request, on a thread with a deep stack.
pub fn run_colour_child(answer: fn(&[u8]) -> Vec<u8>) -> ExitCode {
    let kept = limit(Resource::Core, 0) && limit(Resource::Fsize, 0) && limit(Resource::Nofile, OPEN_FILES);
    if !kept || (cfg!(target_os = "linux") && !limit(Resource::As, ADDRESS_BYTES)) {
        return ExitCode::FAILURE;
    }
    let (send, requests) = channel::<Vec<u8>>();
    let worker = std::thread::Builder::new().stack_size(STACK).spawn(move || {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let mut output = io::stdout().lock();
            for request in requests {
                if write_frame(&mut output, &answer(&request)).is_err() {
                    break;
                }
            }
        }));
        std::process::exit(1);
    });
    if worker.is_err() {
        return ExitCode::FAILURE;
    }
    // No process and no further thread from here on.
    limit(Resource::Nproc, 0);
    // The app holds the input open for as long as it wants the child, which ends with it, also in the middle of a file.
    let mut input = io::stdin().lock();
    while let Ok(request) = read_frame(&mut input, MAX_REQUEST) {
        if send.send(request).is_err() {
            break;
        }
    }
    std::process::exit(0)
}

#[cfg(test)]
#[path = "colour_tests.rs"]
mod tests;
