//! Starting a process and containing it.

use std::os::unix::process::CommandExt;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Error;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::cgroup::{verify, Scope};
use crate::error::Kind;
use crate::host::{Event, ProcessHost};
use crate::launch::{prepare, Launch};
use crate::leader::{Leader, Unowned};
use crate::options::{Options, Stream};
use crate::pipe::OutputPipe;
use crate::process::{Containment, Process, StderrOutput};
use crate::procfs::Procfs;
use crate::proof::{Identity, Reason};
use crate::reader::{LineReader, MAX_FRAME_SIZE};
use crate::ring::{RingBuffer, STDERR_RING_CAPACITY};
use crate::signal::{group_has_members, signal_group, Sig};
use crate::stdin::Stdin;
use crate::table::Table;
use crate::tracker::Tracker;

/// How long `systemd-run` has to move the process into its scope, and the start token to be read.
const VERIFY_TIMEOUT: Duration = Duration::from_secs(2);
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
    let mut command = Command::new(&launch.program);
    if let Some(name) = launch.argv.first() {
        command.as_std_mut().arg0(name);
    }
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

/// The table processes are read from without a scope, and the start token of the unreaped child.
async fn identify(options: &Options, pid: i32) -> Option<(Arc<dyn Table>, String)> {
    #[cfg(target_os = "macos")]
    if !options.paths.uses_procfs() {
        let table: Arc<dyn Table> = Arc::new(crate::macos::Sysctl);
        let token = table.start_token(pid).ok()?;
        return Some((table, token));
    }
    let procfs = Arc::new(Procfs::new(options.paths.proc_root()));
    let token = poll_for(VERIFY_TIMEOUT, || procfs.child_token(pid)).await?;
    Some((procfs, token))
}

/// Whether the launcher gave up: `systemd-run` exits at once when it cannot make the unit, for
/// one because the scope of the session still has processes.
fn refused(unowned: &mut Unowned, pid: i32) -> bool {
    let exited = unowned.0.as_mut().and_then(|child| child.try_wait().ok().flatten());
    if exited.is_none_or(|status| status.success()) {
        return false;
    }
    // Nothing of a refused spawn stays running. The group id is not free while it has members.
    if group_has_members(pid) {
        let _ = signal_group(pid, Sig::KILL);
    }
    true
}

async fn contain(host: &ProcessHost, options: &Options, pid: i32, unit: Option<&str>, unowned: &mut Unowned) -> Result<Contained, Error> {
    let paths = &options.paths;
    let mut scope: Option<Scope> = None;
    let mut uncontained = None;
    match unit {
        Some(unit) => {
            scope = poll_for(VERIFY_TIMEOUT, || verify(paths.cgroup_root(), paths.proc_root(), pid, unit)).await;
            if scope.is_none() {
                if refused(unowned, pid) {
                    return Err(Kind::StartFailed.because("systemd-run exited before the scope was made"));
                }
                uncontained = Some(Reason::ScopeUnverified);
            }
        }
        None if paths.uses_procfs() => uncontained = Some(Reason::ScopeUnavailable),
        None => {}
    }
    let (table, start_token) = identify(options, pid).await.ok_or_else(|| Kind::StartFailed.because("read process start token"))?;
    let mut identity = Identity { pid, start_token, scope_unit: String::new() };
    let containment = match scope {
        Some(scope) => {
            identity.scope_unit.clone_from(&scope.unit);
            Containment::Scope(scope)
        }
        None => {
            let tracker = Tracker::new(pid, &identity.start_token, table, options.stop_only);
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
        let launch = prepare(self, &options).await?;
        let child = command(&launch, &options).spawn().map_err(|err| Kind::StartFailed.because(err.kind()))?;
        let pid = child.id().and_then(|pid| i32::try_from(pid).ok()).filter(|pid| *pid > 1);
        let mut unowned = Unowned(Some(child));
        let (Some(pid), Some(child)) = (pid, unowned.0.as_mut()) else {
            return Err(Kind::StartFailed.because("no process id"));
        };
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

        let contained = match contain(self, &options, pid, launch.unit.as_deref(), &mut unowned).await {
            Ok(contained) => contained,
            Err(err) => {
                abandon(&mut unowned).await;
                return Err(err);
            }
        };
        let tracker = match &contained.containment {
            Containment::Tracked(tracker) => Some(Arc::clone(tracker)),
            Containment::Scope(_) => None,
        };
        let (session_id, started) = (options.session_id.clone(), Instant::now());
        let (frames, stderr_bytes, sealed) = (lines.frame_counter(), Arc::clone(&stderr.bytes), stdin.clone());
        let monitor = Arc::clone(&self.0.monitor);
        let refused = tracker.clone();
        let started_leader = Leader::start(&self.0.supervisor, pid, unowned, move |exit| {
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
                    tracker.leader_exited.store(true, Ordering::Release);
                    self.0.monitor.release(&tracker);
                }
                return Err(err);
            }
        };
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
