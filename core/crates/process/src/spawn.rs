//! Starting a process and containing it.

use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Error;
use fugue_platform::{children, nofile};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::adopt;
use crate::cgroup::{verify, Scope};
use crate::env::Env;
use crate::error::Kind;
use crate::host::{Event, ProcessHost};
use crate::launch::{prepare, Launch, PROBE_TIMEOUT};
use crate::leader::{self, Leader, State, Unowned};
use crate::options::{Options, Stream};
use crate::paths::Paths;
use crate::pipe::OutputPipe;
use crate::process::{Containment, Process, StderrOutput};
use crate::procfs::Procfs;
use crate::proof::{Identity, Reason};
use crate::reader::{LineReader, MAX_FRAME_SIZE};
use crate::ring::{RingBuffer, STDERR_RING_CAPACITY};
use crate::stdin::Stdin;
use crate::table::Table;
use crate::tracker::Tracker;

/// How long `systemd-run` has to move the process into its scope, and the start token to be read.
const VERIFY_TIMEOUT: Duration = Duration::from_secs(2);

/// How long the launcher probe may take, and how long a new child is given to show what names it
/// and to reach its scope. A test sets its own, so that a busy machine does not decide them.
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub probe: Duration,
    pub token: Duration,
    pub scope: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { probe: PROBE_TIMEOUT, token: VERIFY_TIMEOUT, scope: VERIFY_TIMEOUT }
    }
}
pub(crate) const POLL: Duration = Duration::from_millis(10);

/// Runs `check` every few milliseconds until it gives a value or `timeout` passed.
async fn poll_for<T>(timeout: Duration, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(found) = check() {
            return Some(found);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(POLL).await;
    }
}

fn command(launch: &Launch, options: &Options) -> Command {
    let mut command = Command::from(nofile::command(launch.program.as_os_str(), launch.argv.first().map(AsRef::as_ref)));
    command.args(launch.argv.iter().skip(1));
    // Nothing is inherited from the host's environment.
    command.env_clear().envs(launch.env.iter());
    if let Some(cwd) = &options.cwd {
        command.current_dir(cwd);
    }
    command.process_group(0);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

/// The contained child and what was recorded about it.
struct Contained {
    identity: Identity,
    containment: Containment,
    uncontained: Option<Reason>,
}

/// The table processes are read from without a scope, and the start token of the child. Read
/// before anything can reap it, so one that already exited still has its token.
async fn identify(options: &Options, pid: i32, limit: Duration) -> Option<(Arc<dyn Table>, String)> {
    #[cfg(target_os = "macos")]
    if !options.paths.uses_procfs() {
        let token = crate::macos::child_token(pid)?;
        return Some((Arc::new(crate::macos::Sysctl), token));
    }
    let procfs = Arc::new(Procfs::new(options.paths.proc_root()));
    let token = poll_for(limit, || procfs.child_token(pid)).await?;
    Some((procfs, token))
}

/// What one look learned: the scope, or how the child ended without one. The exit is read first,
/// so a child that ends between the two reads is seen in its scope by the next look.
pub(crate) fn look<T>(ended: impl FnOnce() -> Option<i32>, verify: impl FnOnce() -> Option<T>) -> Option<Result<T, i32>> {
    let ended = ended();
    verify().map(Ok).or_else(|| ended.map(Err))
}

/// The scope the kernel moved the child into, or `None` once it ended or time ran out unseen.
async fn verify_scope(options: &Options, pid: i32, unit: &str, limit: Duration) -> Result<Option<Scope>, Error> {
    let paths = &options.paths;
    // A signal reads as its number plus 128.
    let code = || match leader::look_at(pid) {
        State::Running => None,
        State::Ended(exit) => Some(exit.code.unwrap_or_else(|| exit.signal.unwrap_or_default() + 128)),
        State::Lost => Some(0),
    };
    let seen = poll_for(limit, || look(code, || verify(paths.cgroup_root(), paths.proc_root(), pid, unit))).await;
    match seen {
        Some(Ok(scope)) => Ok(Some(scope)),
        // systemd-run exits so when it cannot make the unit, for one because the scope of the
        // session still has processes.
        Some(Err(code @ 1..)) => Err(Kind::StartFailed.because(format_args!("exited with code {code} before the scope was made"))),
        Some(Err(_)) | None => Ok(None),
    }
}

/// Kills the scope of a spawn that does not reach its caller.
struct ScopeGuard(Option<Arc<Scope>>);

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        if let Some(scope) = self.0.take() {
            let _ = scope.kill(0);
        }
    }
}

/// Kills the scope of a spawn that is dropped while its scope is still being verified: a child
/// that already left the group is reached through nothing else.
struct Unverified<'a>(Option<(Paths, i32, &'a str)>);

impl Drop for Unverified<'_> {
    fn drop(&mut self) {
        if let Some((paths, pid, unit)) = self.0.take() {
            if let Some(scope) = verify(paths.cgroup_root(), paths.proc_root(), pid, unit) {
                let _ = scope.kill(0);
            }
        }
    }
}

async fn contain(host: &ProcessHost, options: &Options, pid: i32, unit: Option<&str>, mark: Option<String>) -> Result<Contained, Error> {
    let limits = host.0.limits;
    let found = identify(options, pid, limits.token).await;
    let (table, start_token) = found.ok_or_else(|| Kind::StartFailed.because("read process start token"))?;
    let mut scope = None;
    let mut uncontained = None;
    match unit {
        Some(unit) => {
            scope = verify_scope(options, pid, unit, limits.scope).await?.map(Arc::new);
            if scope.is_none() {
                uncontained = Some(Reason::ScopeUnverified);
            }
        }
        None if options.paths.uses_procfs() => uncontained = Some(Reason::ScopeUnavailable),
        None => {}
    }
    let mut identity = Identity { pid, start_token, scope_unit: String::new() };
    let containment = match scope {
        Some(scope) => {
            identity.scope_unit.clone_from(&scope.unit);
            Containment::Scope(scope)
        }
        None => {
            let tracker = Tracker::new(pid, &identity.start_token, table, options.stop_only);
            if let Some(mark) = mark {
                // Set once, before the first read.
                let _ = tracker.mark.set(mark);
            }
            if let Some(unit) = unit {
                let _ = tracker.asked.set((options.paths.clone(), unit.to_owned()));
            }
            // A failed read here is made up by the sweeps.
            let _ = tracker.snapshot();
            host.0.monitor.add(Arc::clone(&tracker));
            Containment::Tracked(tracker)
        }
    };
    Ok(Contained { identity, containment, uncontained })
}

/// Kills a child whose containment failed and waits a bounded time for it.
async fn abandon(unowned: &mut Unowned) {
    unowned.kill();
    if let Some(child) = unowned.0.as_mut() {
        let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
    }
}

fn stderr_output(host: &ProcessHost, child: &mut Child, options: &Options) -> Result<StderrOutput, Error> {
    let pipe = child.stderr.take().map(OutputPipe::new).ok_or_else(|| Kind::StartFailed.because("no stderr pipe"))?;
    let ring = Arc::new(RingBuffer::new(STDERR_RING_CAPACITY));
    let bytes = Arc::new(AtomicU64::new(0));
    let mut reader = None;
    let drained = CancellationToken::new();
    if options.stderr_lines {
        let mut lines = LineReader::new(pipe.clone(), MAX_FRAME_SIZE);
        if let Some(tap) = options.frame_tap.clone() {
            lines.set_on_frame(move |frame| tap.tap(Stream::Stderr, frame));
        }
        reader = Some(lines);
    } else {
        let (mut source, ring, bytes, done, tap) =
            (pipe.clone(), Arc::clone(&ring), Arc::clone(&bytes), drained.clone().drop_guard(), options.frame_tap.clone());
        host.0.supervisor.spawn("process.stderr_drain", move |shutdown| async move {
            let _done = done;
            let mut chunk = vec![0; 16 * 1024];
            loop {
                let read = tokio::select! {
                    () = shutdown.cancelled() => return Ok(()),
                    read = source.read(&mut chunk) => read,
                };
                // A read fails when the host closed the pipe, which ends the drain like its end.
                let Ok(length @ 1..) = read else { return Ok(()) };
                bytes.fetch_add(length as u64, Ordering::Relaxed);
                if let Some(tap) = &tap {
                    tap.tap(Stream::Stderr, &chunk[..length]);
                }
                ring.write(&chunk[..length]);
            }
        })?;
    }
    let ended = if options.stderr_lines { pipe.ended().clone() } else { drained };
    Ok(StderrOutput { pipe, reader, ring, bytes, ended })
}

impl ProcessHost {
    /// Starts a process in its own process group, contained in a systemd user scope where one can
    /// be made and tracked through the process table where not. Dropping the future kills what it
    /// started.
    pub async fn spawn(&self, options: Options) -> Result<Process, Error> {
        let mut launch = prepare(self, &options).await?;
        // Without a scope, a process the host adopts is told apart by this (FUG-655).
        let mark = (options.claims_orphans && launch.unit.is_none()).then(adopt::mark).flatten();
        if let Some(mark) = &mark {
            launch.env.set(adopt::MARK, mark);
        }
        let mut command = command(&launch, &options);
        let start = if options.claims_orphans { children::spawn_vendor } else { children::spawn };
        let child = self.fork(|| start(&mut command))?;
        let pid = child.id().and_then(|pid| i32::try_from(pid).ok()).filter(|pid| *pid > 1);
        let mut unowned = Unowned(Some(child));
        let (Some(pid), Some(child)) = (pid, unowned.0.as_mut()) else {
            return Err(Kind::StartFailed.because("no process id"));
        };
        // Declared after `unowned`, so it drops while the child is not reaped.
        let listed = self.listed(pid);
        if let Some(unit) = &launch.unit {
            listed.ask(options.paths.clone(), unit.clone());
        }
        let stdin = Stdin::new(child.stdin.take(), options.frame_tap.clone());
        let stdout = child.stdout.take().map(OutputPipe::new).ok_or_else(|| Kind::StartFailed.because("no stdout pipe"))?;
        let stderr = stderr_output(self, child, &options)?;
        let limit = match options.stdout_frame_limit {
            limit @ 1.. if limit < MAX_FRAME_SIZE => limit,
            _ => MAX_FRAME_SIZE,
        };
        let mut lines = LineReader::new(stdout.clone(), limit);
        if let Some(tap) = options.frame_tap.clone() {
            lines.set_on_frame(move |frame| tap.tap(Stream::Stdout, frame));
        }
        let report = Arc::clone(&self.0.report);
        report(Event::Spawned { session_id: options.session_id.clone(), pid });

        let mut unverified = Unverified(launch.unit.as_deref().map(|unit| (options.paths.clone(), pid, unit)));
        let contained = match contain(self, &options, pid, launch.unit.as_deref(), mark).await {
            Ok(contained) => contained,
            Err(err) => {
                // Before the reap: afterwards the guard finds no process under this pid.
                drop(unverified);
                abandon(&mut unowned).await;
                return Err(err);
            }
        };
        listed.contain(contained.containment.clone());
        let (tracker, mut guard) = match &contained.containment {
            Containment::Tracked(tracker) => (Some(Arc::clone(tracker)), ScopeGuard(None)),
            Containment::Scope(scope) => (None, ScopeGuard(Some(Arc::clone(scope)))),
        };
        let (session_id, started) = (options.session_id.clone(), Instant::now());
        let (frames, stderr_bytes, sealed) = (lines.frame_counter(), Arc::clone(&stderr.bytes), stdin.clone());
        let monitor = Arc::clone(&self.0.monitor);
        let refused = tracker.clone();
        let (holding, releasing) = (tracker.clone(), tracker.clone());
        // A scope is the truth about its tree, so its leader is never held.
        let holds = move || holding.as_ref().is_some_and(|tracker| tracker.group_occupied());
        let before_reap = move || {
            drop(listed);
            if let Some(tracker) = releasing {
                tracker.leader_held.store(false, Ordering::Release);
            }
        };
        let started_leader = Leader::start(&self.0.supervisor, pid, unowned, holds, before_reap, move |exit| {
            sealed.seal();
            if let Some(tracker) = tracker {
                tracker.leader_exited.store(true, Ordering::Release);
                monitor.release(&tracker);
            }
            report(Event::Exited {
                session_id,
                pid,
                exit_code: exit.code,
                signal: exit.signal,
                duration: started.elapsed(),
                stdout_frames: frames.load(Ordering::Relaxed),
                stderr_bytes: stderr_bytes.load(Ordering::Relaxed),
            });
        });
        let leader = match started_leader {
            Ok(leader) => leader,
            Err(err) => {
                // The dropped task killed the child; its tree must not stay swept for ever.
                if let Some(tracker) = refused {
                    tracker.leader_held.store(false, Ordering::Release);
                    tracker.leader_exited.store(true, Ordering::Release);
                    self.0.monitor.release(&tracker);
                }
                return Err(err);
            }
        };
        guard.0 = None;
        unverified.0 = None;
        // The child has its environment. The host keeps no copy, which may hold a token.
        let mut options = options;
        options.env = Env::default();
        Ok(Process::new(
            self.clone(),
            options,
            leader,
            stdin,
            (stdout, lines),
            stderr,
            contained.identity,
            contained.containment,
            contained.uncontained,
        ))
    }
}
