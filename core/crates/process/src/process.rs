//! A spawned process.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::Error;
use fugue_platform::nofile;
use tokio_util::sync::CancellationToken;

use crate::cgroup::Scope;
use crate::error::Kind;
use crate::host::ProcessHost;
use crate::leader::{Exit, Leader};
use crate::options::Options;
use crate::pipe::OutputPipe;
use crate::proof::{Identity, Reason};
use crate::reader::LineReader;
use crate::ring::RingBuffer;
use crate::stdin::Stdin;
use crate::tracker::Tracker;

/// What holds the tree together.
#[derive(Clone)]
pub(crate) enum Containment {
    Scope(Arc<Scope>),
    Tracked(Arc<Tracker>),
}

impl Containment {
    pub(crate) fn owns_pid(&self, pid: i32) -> Result<bool, Error> {
        if pid <= 1 {
            return Err(Kind::IdentityMismatch.because("invalid pid"));
        }
        match self {
            Containment::Scope(scope) => scope.holds(pid).map_err(|why| Kind::IdentityMismatch.because(why)),
            Containment::Tracked(tracker) => tracker
                .owns(pid)
                .map_err(|err| Kind::IdentityMismatch.because(format_args!("scan the process table: {}", err.kind())))?
                .ok_or_else(|| Kind::IdentityMismatch.because("the pid is not in the process table")),
        }
    }
}

pub(crate) struct StderrOutput {
    pub pipe: OutputPipe,
    pub reader: Option<LineReader<OutputPipe>>,
    pub ring: Arc<RingBuffer>,
    pub bytes: Arc<std::sync::atomic::AtomicU64>,
    /// Cancelled once stderr reached its end and was taken.
    pub ended: CancellationToken,
}

type Lines = Mutex<Option<LineReader<OutputPipe>>>;

/// A process and its tree. Dropping it leaves them running: a tree is ended by
/// [`Process::stop`], or reaped by a later host from its [`Identity`].
pub struct Process {
    pub(crate) host: ProcessHost,
    pub(crate) options: Options,
    pub(crate) leader: Leader,
    pub(crate) stdin: Stdin,
    pub(crate) stdout: OutputPipe,
    stdout_lines: Lines,
    pub(crate) stderr: OutputPipe,
    stderr_lines: Lines,
    pub(crate) stderr_ended: CancellationToken,
    ring: Arc<RingBuffer>,
    identity: Identity,
    pub(crate) containment: Containment,
    pub(crate) uncontained: Option<Reason>,
    pub(crate) stopping: tokio::sync::Mutex<()>,
    /// A stop closed a pipe that was held open: later ones must not take that for its end.
    pub(crate) pipe_held: AtomicBool,
}

fn taken(lines: &Lines) -> Option<LineReader<OutputPipe>> {
    lines.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl Process {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        host: ProcessHost,
        options: Options,
        leader: Leader,
        stdin: Stdin,
        stdout: (OutputPipe, LineReader<OutputPipe>),
        stderr: StderrOutput,
        identity: Identity,
        containment: Containment,
        uncontained: Option<Reason>,
    ) -> Self {
        Self {
            host,
            options,
            leader,
            stdin,
            stdout: stdout.0,
            stdout_lines: Mutex::new(Some(stdout.1)),
            stderr: stderr.pipe,
            stderr_lines: Mutex::new(stderr.reader),
            stderr_ended: stderr.ended,
            ring: stderr.ring,
            identity,
            containment,
            uncontained,
            stopping: tokio::sync::Mutex::new(()),
            pipe_held: AtomicBool::new(false),
        }
    }

    pub fn pid(&self) -> i32 {
        self.leader.pid
    }

    /// What a later host start needs to reap this tree.
    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// The stdout frames; only the first call gets them. The caller must read them to the end,
    /// or a stop reports the pipe as held open.
    pub fn take_stdout(&self) -> Option<LineReader<OutputPipe>> {
        taken(&self.stdout_lines)
    }

    /// The stderr frames, with [`Options::stderr_lines`]; only the first call gets them.
    pub fn take_stderr(&self) -> Option<LineReader<OutputPipe>> {
        taken(&self.stderr_lines)
    }

    /// The last 64 KiB of stderr, without [`Options::stderr_lines`]. It may hold secrets.
    pub fn stderr_ring(&self) -> &RingBuffer {
        &self.ring
    }

    pub fn stdin(&self) -> Stdin {
        self.stdin.clone()
    }

    /// See [`Stdin::write_line`].
    pub async fn write_line(&self, line: &[u8]) -> Result<(), Error> {
        self.stdin.write_line(line).await
    }

    /// See [`Stdin::write_raw`].
    pub async fn write_raw(&self, bytes: &[u8]) -> Result<(), Error> {
        self.stdin.write_raw(bytes).await
    }

    pub async fn close_stdin(&self) {
        self.stdin.close().await;
    }

    /// How the leader ended, `None` while it runs.
    pub fn exit(&self) -> Option<Exit> {
        self.leader.exit()
    }

    /// The start failure of a program that the host's launcher could not run
    /// ([`fugue_platform::nofile`]): what a direct spawn of it returns. Ask once [`Process::stop`]
    /// returned, as before that the launcher's line may be on its way. Not with
    /// [`Options::stderr_lines`], where that line is among the frames.
    pub fn start_failure(&self) -> Option<Error> {
        let code = self.exit().and_then(|exit| exit.code);
        nofile::not_started(code, &self.ring.tail()).map(|why| Kind::StartFailed.because(why.kind()))
    }

    /// Waits for the leader to end. `None` if the host shut down first.
    pub async fn wait(&self) -> Option<Exit> {
        self.leader.wait().await
    }

    /// Whether `pid` runs inside this containment: a member of the scope, or reached by the
    /// tracker from the leader. The Host API uses it to keep a vendor process from acting as a
    /// local client, so anything unknown is an error and the caller refuses.
    pub fn owns_pid(&self, pid: i32) -> Result<bool, Error> {
        self.containment.owns_pid(pid)
    }

    /// Whether the containment is verified to hold no live member. Unreadable is an error.
    pub fn tree_empty(&self) -> Result<bool, Error> {
        match &self.containment {
            Containment::Scope(scope) => scope.empty().map_err(|why| Kind::IdentityMismatch.because(why)),
            Containment::Tracked(tracker) => {
                tracker.is_empty().map_err(|err| Kind::IdentityMismatch.because(format_args!("scan the process table: {}", err.kind())))
            }
        }
    }
}
