//! Spawning a session process, the handshake and the stop.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_process::{Env, Identity, Interrupt, Options, Process, ProcessHost, Stdin, StopProof, StopTimeouts};
use fugue_vendor_contract::{handshake_timeout, ExitStatus, PeerOwner, Session, SlashCommand, Spawning, StartSpec};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::adapter::ClaudeAdapter;
use super::events::ClaudeEvents;
use super::launch::{session_argv, session_env};
use super::reader::{self, Handshake};
use super::shared::{lock, Shared, State};
use crate::{control_request, ControlRequest, Normalizer, Titler, INITIALIZE_ID_PREFIX};

/// Observations buffered for a host that is behind; then the reader waits.
const EVENT_BUFFER: usize = 256;
/// The pause before the one retry of a spawn whose scope was not free yet.
const RESPAWN_PAUSE: Duration = Duration::from_millis(200);
pub(super) const STOP_INTERRUPT_ID: &str = "req-stop-interrupt";
/// How long a stop waits for the CLI to take its interrupt before stdin is closed. It comes out of
/// the time the stop order gives the interrupt, so a stop is no longer for it.
const STOP_INTERRUPT_WAIT: Duration = Duration::from_millis(1500);

/// One running Claude Code session. Dropping it stops the process tree.
pub struct ClaudeSession {
    pub(super) shared: Arc<Shared>,
    events: Mutex<Option<ClaudeEvents>>,
}

/// What the stop order asks of the CLI before its stdin is closed.
#[derive(Default)]
pub(super) struct StopAsk {
    /// The handshake is done, so the CLI may be running something.
    pub(super) ready: CancellationToken,
    /// The CLI answered the interrupt of the stop.
    pub(super) answered: CancellationToken,
}

/// The first step of the stop order: the protocol interrupt, then the end of stdin. In this order,
/// because the CLI does not heed the end of its input while a tool runs. It cancels the queued
/// messages too, so that the CLI goes on with none. All of it is bounded, and a CLI that reads
/// nothing only has its stdin closed.
fn stop_interrupt(write: Arc<tokio::sync::Mutex<()>>, ask: Arc<StopAsk>) -> Interrupt {
    Arc::new(move |stdin| {
        let (write, ask) = (Arc::clone(&write), Arc::clone(&ask));
        Box::pin(async move {
            let asked = async {
                if ask.ready.is_cancelled() {
                    interrupt_first(&stdin, &write, &ask.answered).await
                } else {
                    Ok(())
                }
            };
            let sent = tokio::time::timeout(STOP_INTERRUPT_WAIT, asked).await.unwrap_or(Ok(()));
            stdin.close().await;
            sent
        })
    })
}

async fn interrupt_first(stdin: &Stdin, write: &tokio::sync::Mutex<()>, answered: &CancellationToken) -> Result<(), Error> {
    let line = control_request(STOP_INTERRUPT_ID, &ControlRequest::stop(true))?;
    let one = write.lock().await;
    let written = stdin.write_line(&line).await;
    drop(one);
    match written {
        Ok(()) => answered.cancelled().await,
        Err(error) if fugue_process::kind_of(&error) != Some(fugue_process::Kind::StdinClosed) => return Err(error),
        Err(_) => {}
    }
    Ok(())
}

/// The stop times of a session: the interrupt step has its own wait taken out of it.
fn stop_timeouts() -> StopTimeouts {
    let timeouts = StopTimeouts::default();
    StopTimeouts { interrupt: timeouts.interrupt - STOP_INTERRUPT_WAIT, ..timeouts }
}

/// A stop of the previous process of this session may still hold its scope for a moment: one
/// retry.
async fn spawn(host: &ProcessHost, options: Options) -> Result<Process, Error> {
    match host.spawn(options.clone()).await {
        Err(error) if fugue_process::kind_of(&error) == Some(fugue_process::Kind::StartFailed) => {
            tokio::time::sleep(RESPAWN_PAUSE).await;
            host.spawn(options).await
        }
        result => result,
    }
}

impl ClaudeSession {
    /// Held by a test, keeps an answer's writer from going on after its write.
    #[cfg(test)]
    pub(crate) fn answer_written(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.shared.answer_written)
    }

    /// Held by a test, keeps every line from being written.
    #[cfg(test)]
    pub(crate) fn writer_held(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.shared.write)
    }

    /// Whether the CLI's answer to the interrupt of a stop was seen.
    #[cfg(test)]
    pub(crate) fn stop_answered(&self) -> bool {
        self.shared.stop_ask.answered.is_cancelled()
    }

    /// The lock that every write to the CLI takes, for the test that holds it.
    #[cfg(test)]
    pub(crate) fn write_lock(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.shared.write)
    }

    /// Spawns the CLI and waits for its handshake: the initialize answer or `system/init`,
    /// whichever comes first. On any failure the tree is stopped.
    pub(super) async fn start(adapter: ClaudeAdapter, spec: StartSpec, spawning: Option<Spawning>) -> Result<Self, Error> {
        if !spec.cwd.is_absolute() {
            return Err(Error::new(Code::InvalidArgument, "claude: the working directory must be absolute"));
        }
        let config = &adapter.config;
        // Held until the session is listed: a shutdown waits for it and then stops it.
        let admitted = adapter.running.admit().await?;
        let binary = adapter.resolve()?;
        let argv = session_argv(&binary, &spec)?;
        let env: Env = session_env(&config.host_env, &spec);
        let init_id = format!(
            "{INITIALIZE_ID_PREFIX}{}",
            config.ids.new_id().map_err(|_| Error::new(Code::Internal, "generate initialize request id"))?
        );
        let initialize = control_request(&init_id, &ControlRequest::Initialize)?;

        let write = Arc::new(tokio::sync::Mutex::new(()));
        let stop_ask = Arc::new(StopAsk::default());
        let options = Options {
            argv,
            cwd: Some(spec.cwd.clone()),
            env,
            session_id: spec.session_id.clone(),
            xdg_runtime_dir: config.xdg_runtime_dir.clone(),
            memory_max: spec.memory_max.clone(),
            cpu_weight: spec.cpu_weight,
            interrupt: Some(stop_interrupt(Arc::clone(&write), Arc::clone(&stop_ask))),
            claims_orphans: true,
            timeouts: stop_timeouts(),
            on_escalation: config.on_escalation.clone(),
            ..Options::default()
        };
        let spawned = spawning.map(|spawning| spawning());
        let process = spawn(&config.processes, options).await?;
        let lines = process.take_stdout().ok_or_else(|| Error::new(Code::Internal, "claude stdout is not available"))?;

        let mut normalizer = Normalizer::new(&spec.session_id, Arc::clone(&config.redactor));
        normalizer.seed_subagents(&spec.subagents);
        let home = config.host_env.iter().find(|(name, _)| name == "HOME").map(|(_, value)| Path::new(value));
        normalizer.set_places(&spec.cwd, home);
        let (send, receive) = mpsc::channel(EVENT_BUFFER);
        let state = State { effort: spec.effort.clone(), ..State::default() };
        let shared = Arc::new(Shared::new(
            process,
            Arc::clone(&config.ids),
            Arc::clone(&config.redactor),
            normalizer,
            write,
            stop_ask,
            state,
            Titler::new(spec.has_title),
            send,
            Handle::current(),
        ));
        // Held from here on: every early return, and a dropped start, stops the tree.
        let events = ClaudeEvents::new(receive, &shared);
        let session = Self { shared, events: Mutex::new(Some(events)) };
        admitted.list(&session.shared);
        if let Some(spawned) = spawned {
            spawned(session.peer_owner());
        }
        let (ready, handshake) = oneshot::channel();
        let budget = config.handshake_timeout;
        tokio::spawn(reader::run(Arc::clone(&session.shared), lines, Handshake { init_id, ready: Some(ready) }));

        let ready = async {
            session.shared.write_line(initialize).await?;
            handshake.await.unwrap_or_else(|_| Err(Error::new(Code::Internal, "claude session failed before the handshake")))
        };
        let result = tokio::time::timeout(budget, ready).await.unwrap_or_else(|_| Err(handshake_timeout()));
        let result = match result {
            Ok(()) => {
                session.shared.stop_ask.ready.cancel();
                session.apply_start_mode(&spec.permission_mode).await
            }
            error => error,
        };
        match result {
            Ok(()) => Ok(session),
            Err(error) => {
                session.stop().await;
                // A CLI that never ran is a failed start, not a handshake that went wrong.
                Err(session.shared.process.start_failure().unwrap_or(error))
            }
        }
    }

    async fn apply_start_mode(&self, mode: &str) -> Result<(), Error> {
        if mode.is_empty() || self.permission_mode() == mode {
            return Ok(());
        }
        self.set_permission_mode(mode).await.map(drop)
    }

    /// Runs the stop order, once; every call gets the same proof. The work goes on when a caller
    /// stops waiting.
    pub(super) async fn stop(&self) -> Option<StopProof> {
        begin_stop(&self.shared);
        self.shared.stopped.cancelled().await;
        *lock(&self.shared.proof)
    }

    /// The observations, once.
    pub fn events(&self) -> Option<ClaudeEvents> {
        lock(&self.events).take()
    }

    /// The vendor's latest slash command list.
    pub fn slash_commands(&self) -> Vec<SlashCommand> {
        lock(&self.shared.normalizer).slash_commands()
    }

    pub fn pid(&self) -> i32 {
        self.shared.process.pid()
    }

    /// What a later host start needs to reap this tree.
    pub fn identity(&self) -> Identity {
        PeerOwner::identity(self.shared.as_ref())
    }

    /// Whether `pid` belongs to this session's tree; an unreadable tree is an error and the caller
    /// refuses.
    pub fn owns_pid(&self, pid: i32) -> Result<bool, Error> {
        self.shared.process.owns_pid(pid)
    }

    /// Whether the containment is verified to hold no live process.
    pub fn tree_empty(&self) -> Result<bool, Error> {
        self.shared.process.tree_empty()
    }

    /// How the process ended. The tail is raw vendor stderr: redact and bound it before use.
    pub fn exit_status(&self) -> ExitStatus {
        let code = self.shared.process.exit().and_then(|exit| exit.code);
        ExitStatus { code, stderr_tail: fugue_platform::redact::Secret::new(self.shared.process.stderr_ring().tail()) }
    }
}

impl PeerOwner for Shared {
    fn identity(&self) -> Identity {
        self.process.identity().clone()
    }

    fn owns_pid(&self, pid: i32) -> Result<bool, Error> {
        self.process.owns_pid(pid)
    }

    fn tree_empty(&self) -> Result<bool, Error> {
        self.process.tree_empty()
    }
}

/// Starts the stop of a session, if nothing has. It runs on the session's runtime, so any thread
/// may ask.
pub(super) fn begin_stop(shared: &Arc<Shared>) {
    {
        let mut state = shared.state();
        if shared.closing.is_cancelled() {
            return;
        }
        shared.closing.cancel();
        state.phase = super::shared::Phase::Closed;
        state.end_turn();
        state.own_done.cancel();
        state.waiters.clear();
    }
    lock(&shared.normalizer).close();
    let shared = Arc::clone(shared);
    // Made outside the task: a runtime that is gone drops the task unrun, and `close` must still return.
    let done = shared.stopped.clone().drop_guard();
    shared.runtime.clone().spawn(async move {
        // The order interrupts the CLI and then closes stdin; this closes it on the paths that
        // skip that step.
        let outcome = shared.process.stop(&shared.hurry).await;
        shared.process.close_stdin().await;
        *lock(&shared.proof) = Some(outcome.proof);
        shared.reader_done.cancelled().await;
        drop(done);
    });
}

impl Drop for ClaudeSession {
    fn drop(&mut self) {
        begin_stop(&self.shared);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use fugue_process::StopTimeouts;

    use super::{stop_timeouts, STOP_INTERRUPT_WAIT};

    #[test]
    fn the_wait_for_the_interrupt_is_part_of_the_interrupt_step() {
        assert_eq!(STOP_INTERRUPT_WAIT, Duration::from_millis(1500));
        assert_eq!(stop_timeouts().interrupt + STOP_INTERRUPT_WAIT, StopTimeouts::default().interrupt);
    }
}
