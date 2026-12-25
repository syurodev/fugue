//! The task that owns the spawned child. It alone reaps it, so a signal it sends by pid can never
//! reach a reused one. It sees the exit without reaping, and keeps the child unreaped while the
//! tree asks for it: the pid, which is the group's number, then stays this host's.

use std::time::Duration;

use fugue_platform::errcode::Error;
use fugue_platform::supervise::Supervisor;
use rustix::io::Errno;
use rustix::process::{waitid, Pid, WaitId, WaitIdOptions};
use tokio::process::Child;
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::sleep;

use crate::error::Kind;
use crate::signal::{signal_group, signal_own_child, Sig};

/// How often a held child is asked for again; a stop asks at once.
const HELD_CHECK: Duration = Duration::from_secs(1);

/// How the leader ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Exit {
    /// `None` when a signal ended it.
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

impl Exit {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// The group and leader errors of one signal.
pub(crate) struct Signalled {
    pub group: Result<(), Errno>,
    pub leader: Result<(), Errno>,
}

enum Request {
    Signal(Sig, oneshot::Sender<Signalled>),
    /// Reap now if the child need not be held.
    Release(oneshot::Sender<()>),
}

/// What a look at a child found. It leaves the child unreaped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Running,
    Ended(Exit),
    /// Something else reaped it: how it ended is unknown, and its pid is free.
    Lost,
}

pub(crate) fn look_at(pid: i32) -> State {
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    let Some(pid) = Pid::from_raw(pid) else { return State::Running };
    match waitid(WaitId::Pid(pid), options) {
        Ok(Some(status)) => State::Ended(Exit { code: status.exit_status(), signal: status.terminating_signal() }),
        Err(Errno::CHILD) => State::Lost,
        Ok(None) | Err(_) => State::Running,
    }
}

/// A child that is killed, with its group, unless the task that waits for it took it over: a
/// spawn that is abandoned or refused leaves nothing running.
pub(crate) struct Unowned(pub(crate) Option<Child>);

impl Unowned {
    pub(crate) fn kill(&mut self) {
        // `id` is `None` once the child is reaped, when its pid may be another process.
        if let Some(pid) = self.0.as_ref().and_then(Child::id).and_then(|pid| i32::try_from(pid).ok()) {
            let _ = signal_group(pid, Sig::KILL);
            let _ = signal_own_child(pid, Sig::KILL);
        }
    }
}

impl Drop for Unowned {
    fn drop(&mut self) {
        self.kill();
    }
}

/// A handle on the leader.
pub(crate) struct Leader {
    pub pid: i32,
    exit: watch::Receiver<Option<Exit>>,
    requests: mpsc::UnboundedSender<Request>,
}

impl Leader {
    /// Starts the waiting task. After the exit the child stays unreaped as long as `holds`
    /// says so; `before_reap` runs right before its pid is given back. `on_exit` runs before
    /// anyone sees the exit, and a child that need not be held is reaped by then.
    pub(crate) fn start(
        supervisor: &Supervisor,
        pid: i32,
        mut unowned: Unowned,
        mut holds: impl FnMut() -> bool + Send + 'static,
        before_reap: impl FnOnce() + Send + 'static,
        on_exit: impl FnOnce(Exit) + Send + 'static,
    ) -> Result<Self, Error> {
        let (exited, exit) = watch::channel(None);
        let (requests, mut received) = mpsc::unbounded_channel::<Request>();
        // Listening from before the first look, so no exit is missed.
        let mut child_ended = signal(SignalKind::child()).map_err(|err| Kind::StartFailed.because(err.kind()))?;
        supervisor.spawn("process.wait", move |shutdown| async move {
            // Dropped on every way out, which reaps an exited child or leaves it to the runtime.
            let Some(mut child) = unowned.0.take() else { return Ok(()) };
            let (mut status, mut before_reap, mut on_exit, mut asked) = (None, Some(before_reap), Some(on_exit), None);
            loop {
                let now = look_at(pid);
                let lost = now == State::Lost;
                status = status.or(match now {
                    State::Running => None,
                    State::Ended(exit) => Some(exit),
                    State::Lost => Some(Exit::default()),
                });
                if let Some(status) = status {
                    // A lost child is not ours to hold, and `before_reap` ends signals by its number.
                    let free = lost || !holds();
                    if free {
                        if let Some(before_reap) = before_reap.take() {
                            before_reap();
                        }
                        let _ = child.wait().await;
                    }
                    if let Some(on_exit) = on_exit.take() {
                        on_exit(status);
                        exited.send_replace(Some(status));
                    }
                    if free {
                        // A request that is waiting sees the channel close, which answers it.
                        return Ok(());
                    }
                }
                // Answered also while the leader runs: a stop that could not end it must not wait.
                if let Some(asked) = asked.take() {
                    let _: Result<(), ()> = oneshot::Sender::send(asked, ());
                }
                tokio::select! {
                    () = shutdown.cancelled() => return Ok(()),
                    _ = child_ended.recv(), if status.is_none() => {}
                    () = sleep(HELD_CHECK), if status.is_some() => {}
                    Some(request) = received.recv() => match request {
                        // A dropped reply reads as nothing left to signal.
                        Request::Signal(..) if look_at(pid) == State::Lost => {}
                        Request::Signal(signal, reply) => {
                            // Not reaped: only this task reaps, so the pid is ours.
                            let signalled = Signalled {
                                group: signal_group(pid, signal),
                                leader: signal_own_child(pid, signal),
                            };
                            let _ = reply.send(signalled);
                        }
                        Request::Release(reply) => asked = Some(reply),
                    }
                }
            }
        })?;
        Ok(Self { pid, exit, requests })
    }

    pub(crate) fn exit(&self) -> Option<Exit> {
        *self.exit.borrow()
    }

    /// Waits for the reap. `None` if the host shut down first.
    pub(crate) async fn wait(&self) -> Option<Exit> {
        let mut exit = self.exit.clone();
        let exited = exit.wait_for(Option::is_some).await.ok()?;
        *exited
    }

    /// Signals the leader and its group while it is unreaped. After that the number may be
    /// another process's, so nothing is signalled by it: members are signalled one by one.
    pub(crate) async fn signal(&self, signal: Sig) -> Signalled {
        let (reply, received) = oneshot::channel();
        if self.requests.send(Request::Signal(signal, reply)).is_ok() {
            if let Ok(signalled) = received.await {
                return signalled;
            }
        }
        Signalled { group: Ok(()), leader: Ok(()) }
    }

    /// Has a held child reaped now if nothing needs it any more.
    pub(crate) async fn release_if_empty(&self) {
        let (reply, received) = oneshot::channel();
        if self.requests.send(Request::Release(reply)).is_ok() {
            // An error is a task that already reaped and ended.
            let _ = received.await;
        }
    }
}
