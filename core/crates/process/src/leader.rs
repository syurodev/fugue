//! The task that owns the spawned child. It alone reaps it, so a signal it sends by pid can never
//! reach a reused one.

use std::os::unix::process::ExitStatusExt;

use fugue_platform::errcode::Error;
use fugue_platform::supervise::Supervisor;
use rustix::io::Errno;
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot, watch};

use crate::signal::{group_has_members, signal_group, signal_own_child, Sig};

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

struct Request {
    signal: Sig,
    reply: oneshot::Sender<Signalled>,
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
    /// Starts the waiting task. `on_exit` runs after the reap and before anyone sees the exit.
    pub(crate) fn start(
        supervisor: &Supervisor,
        pid: i32,
        mut unowned: Unowned,
        on_exit: impl FnOnce(Exit) + Send + 'static,
    ) -> Result<Self, Error> {
        let (exited, exit) = watch::channel(None);
        let (requests, mut received) = mpsc::unbounded_channel::<Request>();
        supervisor.spawn("process.wait", move |shutdown| async move {
            let Some(mut child) = unowned.0.take() else { return Ok(()) };
            let status = loop {
                tokio::select! {
                    // At shutdown the child is dropped unreaped; the runtime reaps it later.
                    () = shutdown.cancelled() => return Ok(()),
                    status = child.wait() => break status,
                    Some(request) = received.recv() => {
                        // Not reaped: nothing polled `wait` to completion, so the pid is ours.
                        let signalled = Signalled {
                            group: signal_group(pid, request.signal),
                            leader: signal_own_child(pid, request.signal),
                        };
                        let _ = request.reply.send(signalled);
                    }
                }
            };
            let status = status.map(|status| Exit { code: status.code(), signal: status.signal() }).unwrap_or_default();
            on_exit(status);
            exited.send_replace(Some(status));
            Ok(())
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

    /// Signals the leader and its group while it is unreaped; after that only the group, and only
    /// while it has members, since an empty group's id is free for reuse as well.
    pub(crate) async fn signal(&self, signal: Sig) -> Signalled {
        if self.exit().is_none() {
            let (reply, received) = oneshot::channel();
            if self.requests.send(Request { signal, reply }).is_ok() {
                if let Ok(signalled) = received.await {
                    return signalled;
                }
            }
        }
        let group = if group_has_members(self.pid) { signal_group(self.pid, signal) } else { Ok(()) };
        Signalled { group, leader: Ok(()) }
    }
}
