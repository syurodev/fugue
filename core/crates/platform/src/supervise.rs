//! Supervised tasks. Background work starts through a [`Supervisor`], so it has an owner (the
//! returned [`Task`]), a name, a stop path, a cap on how many run and a bounded shutdown.
//!
//! A panic value is kept out of errors here, and off stderr only in a binary that called
//! [`crate::panics::install`].

use std::future::Future;
use std::num::NonZeroUsize;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use tokio::sync::Semaphore;
#[allow(clippy::disallowed_types)]
use tokio::task::{JoinError, JoinHandle};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::errcode::{Code, Error};

/// How long [`Supervisor::shutdown`] waits for the tasks it dropped at its deadline to be gone.
const DROP_GRACE: Duration = Duration::from_millis(250);

type Report = Arc<dyn Fn(&'static str, &Error) + Send + Sync>;

/// Owns a set of tasks.
pub struct Supervisor {
    stop: CancellationToken,
    /// Cancelled when the shutdown deadline passes: whatever still runs is dropped.
    kill: CancellationToken,
    tracker: TaskTracker,
    slots: Arc<Semaphore>,
    report: Report,
}

impl Supervisor {
    /// A supervisor that runs at most `limit` tasks at once and stops them when `parent` is
    /// cancelled. `report` receives each failure and panic; a cancellation is not one.
    pub fn new(parent: &CancellationToken, limit: NonZeroUsize, report: impl Fn(&'static str, &Error) + Send + Sync + 'static) -> Self {
        Self {
            stop: parent.child_token(),
            kill: CancellationToken::new(),
            tracker: TaskTracker::new(),
            slots: Arc::new(Semaphore::new(limit.get().min(Semaphore::MAX_PERMITS))),
            report: Arc::new(report),
        }
    }

    /// Runs `work` as a task. It ends when `work` returns, or cooperatively when the token it is
    /// given is cancelled; it must watch that token. The token is also cancelled when `work`
    /// returns. A panic becomes an `internal` error without the panic value, which may hold a
    /// secret.
    ///
    /// Refused: an empty name (`invalid_argument`), a supervisor that is stopping (`canceled`), a
    /// full one (`unavailable`), and a caller outside a tokio runtime (`failed_precondition`).
    pub fn spawn<F, Fut>(&self, name: &'static str, work: F) -> Result<Task, Error>
    where
        F: FnOnce(CancellationToken) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), Error>> + Send + 'static,
    {
        if name.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "a supervised task needs a name"));
        }
        // Held until the task is spawned, so a shutdown that starts meanwhile waits for it.
        let _starting = self.tracker.token();
        if self.stop.is_cancelled() {
            return Err(Error::new(Code::Canceled, format!("task {name} not started: the supervisor is stopping")));
        }
        let slot = Arc::clone(&self.slots)
            .try_acquire_owned()
            .map_err(|_| Error::new(Code::Unavailable, format!("task {name} not started: too many tasks are running")))?;
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| Error::new(Code::FailedPrecondition, format!("task {name} not started: no async runtime")))?;

        let cancel = self.stop.child_token();
        let token = cancel.clone();
        let kill = self.kill.clone();
        let report = Arc::clone(&self.report);
        let body = async move { work(token).await };
        let ended = cancel.clone().drop_guard();
        let handle = self.tracker.spawn_on(
            async move {
                let _held = (slot, ended);
                let result = tokio::select! {
                    biased;
                    () = kill.cancelled() => Err(Error::new(Code::Canceled, format!("task {name} abandoned at shutdown"))),
                    outcome = AssertUnwindSafe(body).catch_unwind() => outcome.unwrap_or_else(|_| Err(panicked(name))),
                };
                if let Err(err) = &result {
                    if err.code() != Code::Canceled {
                        report(name, err);
                    }
                }
                result
            },
            &runtime,
        );
        Ok(Task { name, cancel, handle })
    }

    /// The number of tasks that have not returned.
    pub fn running(&self) -> usize {
        self.tracker.len()
    }

    /// Cancels every task and waits up to `deadline` for them to return. What is left then, or
    /// when this future is itself dropped, is dropped at its next await. A missed deadline is
    /// `deadline_exceeded`, returned once the dropped tasks are gone or 250 ms later: a task that
    /// blocks its thread cannot be stopped. No task starts afterwards.
    pub async fn shutdown(&self, deadline: Duration) -> Result<(), Error> {
        let _kill = self.kill.clone().drop_guard();
        self.stop.cancel();
        self.tracker.close();
        if tokio::time::timeout(deadline, self.tracker.wait()).await.is_ok() {
            return Ok(());
        }
        let left = self.tracker.len();
        self.kill.cancel();
        // What is still there after this is blocking its thread; the error already says so.
        let _ = tokio::time::timeout(DROP_GRACE, self.tracker.wait()).await;
        Err(Error::new(Code::DeadlineExceeded, format!("{left} tasks did not stop in time")))
    }
}

/// Dropping the supervisor cancels its tasks; only [`Supervisor::shutdown`] waits for them.
impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn panicked(name: &str) -> Error {
    Error::new(Code::Internal, format!("task {name} panicked"))
}

/// A supervised task. Dropping it leaves the task running.
#[derive(Debug)]
pub struct Task {
    name: &'static str,
    cancel: CancellationToken,
    handle: JoinHandle<Result<(), Error>>,
}

impl Task {
    /// The name the task was started with.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Cancels the task's token and returns without waiting.
    pub fn stop(&self) {
        self.cancel.cancel();
    }

    /// Whether the task has returned.
    pub fn is_finished(&self) -> bool {
        self.handle.is_finished()
    }

    /// Waits for the task to return and gives its result.
    #[allow(clippy::disallowed_types)]
    pub async fn wait(self) -> Result<(), Error> {
        self.handle.await.unwrap_or_else(|err: JoinError| {
            Err(if err.is_cancelled() {
                Error::new(Code::Canceled, format!("task {} was cancelled by the runtime", self.name))
            } else {
                panicked(self.name)
            })
        })
    }
}
