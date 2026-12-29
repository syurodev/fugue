//! What the handle, the reader and the tasks of one session share: the state, the write lock and
//! the routing of the CLI's answers.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::redact::Secret;
use fugue_process::{Process, StopProof};
use fugue_transcript::Redactor;
use fugue_vendor_contract::{session_closed, ControlResponse, Observation};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::events::Queued;
use super::start::StopAsk;
use crate::limits::MAX_INBOUND;
use crate::{control_request, ControlRequest, Normalizer, Titler};

/// Unanswered requests of the CLI; the normalizer remembers no more.
pub(super) const MAX_PENDING: usize = 64;
/// Answered request ids remembered, so that no id is answered twice.
const MAX_ANSWERED: usize = 1024;

/// The bound of an ordinary control request.
pub(super) const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Phase {
    #[default]
    Starting,
    Ready,
    Running,
    Closed,
}

/// A bounded first-in first-out set of ids.
pub(super) struct Ids {
    order: VecDeque<String>,
    limit: usize,
}

impl Ids {
    fn new(limit: usize) -> Self {
        Self { order: VecDeque::new(), limit }
    }

    pub(super) fn clear(&mut self) {
        self.order.clear();
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.order.iter().any(|seen| seen == id)
    }

    pub(super) fn insert(&mut self, id: &str) {
        if !self.contains(id) {
            self.order.push_back(id.to_owned());
            if self.order.len() > self.limit {
                self.order.pop_front();
            }
        }
    }

    pub(super) fn remove(&mut self, id: &str) -> bool {
        let before = self.order.len();
        self.order.retain(|seen| seen != id);
        self.order.len() != before
    }
}

/// One control answer. The payload is vendor data.
pub(super) struct Answer {
    pub(super) response: ControlResponse,
    pub(super) mode: String,
    pub(super) payload: Option<Secret<String>>,
}

pub(super) struct State {
    pub(super) phase: Phase,
    pub(super) turn: String,
    /// Cancelled when the running turn is over.
    pub(super) turn_done: CancellationToken,
    /// Cancelled when a turn is over, for one that waits for the CLI's own turn to end.
    pub(super) own_done: CancellationToken,
    /// The stream ended on a frame over the limit.
    pub(super) frame_too_large: bool,
    pub(super) mode: String,
    /// How often the CLI named its mode, so that a mode the session infers does not go over a
    /// report that came after it.
    pub(super) mode_reports: u64,
    pub(super) effort: String,
    /// The newest `system/init` of this process offers to take a waiting message at once.
    pub(super) send_now: bool,
    /// It lists that a stop may cancel its queued messages.
    pub(super) cancel_queued: bool,
    pub(super) waiters: HashMap<String, oneshot::Sender<Answer>>,
    pub(super) pending: Ids,
    pub(super) answered: Ids,
    /// Requests the vendor took back, or that were refused before anyone was asked.
    pub(super) withdrawn: Ids,
    /// Cancelled when the CLI echoes the answer to a request, or withdraws it.
    pub(super) echoes: HashMap<String, CancellationToken>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            phase: Phase::Starting,
            turn: String::new(),
            turn_done: CancellationToken::new(),
            own_done: CancellationToken::new(),
            frame_too_large: false,
            mode: String::new(),
            mode_reports: 0,
            effort: String::new(),
            send_now: false,
            cancel_queued: false,
            waiters: HashMap::new(),
            pending: Ids::new(MAX_PENDING),
            answered: Ids::new(MAX_ANSWERED),
            withdrawn: Ids::new(MAX_ANSWERED),
            echoes: HashMap::new(),
        }
    }
}

impl State {
    /// Takes over a mode that follows from what was written to the CLI, which says so later if at
    /// all. What it has reported since `reports` was taken is newer.
    pub(super) fn infer_mode(&mut self, mode: &str, reports: u64) {
        if self.mode_reports == reports {
            mode.clone_into(&mut self.mode);
        }
    }

    pub(super) fn end_turn(&mut self) {
        self.turn.clear();
        self.turn_done.cancel();
        self.own_done.cancel();
    }

    pub(super) fn closed_error(&self) -> Error {
        if self.frame_too_large {
            Error::new(Code::FrameTooLarge, "claude output frame exceeds the size limit")
        } else {
            session_closed()
        }
    }
}

pub(super) struct Shared {
    pub(super) process: Process,
    pub(super) ids: Arc<dyn IdGenerator>,
    pub(super) redactor: Arc<dyn Redactor>,
    pub(super) normalizer: Mutex<Normalizer>,
    /// One writer at a time, so that a turn's state and its line go together.
    pub(super) write: Arc<tokio::sync::Mutex<()>>,
    /// Lets a test stand between the write of an answer and what is taken from it.
    #[cfg(test)]
    pub(super) answer_written: Arc<tokio::sync::Mutex<()>>,
    /// Shared with the interrupt step of the stop order.
    pub(super) stop_ask: Arc<StopAsk>,
    /// The refusals that wait to be written.
    pub(super) refusals: Arc<tokio::sync::Semaphore>,
    /// One effort change at a time: it reads, writes and reads back.
    pub(super) effort: tokio::sync::Mutex<()>,
    state: Mutex<State>,
    pub(super) titler: Mutex<Titler>,
    /// `None` once the stream ended, which ends the events.
    pub(super) events: Mutex<Option<mpsc::Sender<Queued>>>,
    /// What the end of the stream settled, told after the queued observations.
    pub(super) last: Arc<Mutex<Option<Observation>>>,
    /// The locks of the vault that dropped text: a live text queued before one is not put together after it.
    pub(super) dropped: Arc<AtomicU64>,
    /// Cancelled when the session is closing: every wait ends.
    pub(super) closing: CancellationToken,
    pub(super) reader_done: CancellationToken,
    /// Cancelled once the tree is stopped and `proof` is set.
    pub(super) stopped: CancellationToken,
    /// Cancelled when the stop must not wait for the vendor any more: the tree is killed.
    pub(super) hurry: CancellationToken,
    pub(super) proof: Mutex<Option<StopProof>>,
    /// Where the stop order runs, whichever thread asks for it.
    pub(super) runtime: Handle,
}

impl Shared {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        process: Process,
        ids: Arc<dyn IdGenerator>,
        redactor: Arc<dyn Redactor>,
        normalizer: Normalizer,
        write: Arc<tokio::sync::Mutex<()>>,
        stop_ask: Arc<StopAsk>,
        state: State,
        titler: Titler,
        events: mpsc::Sender<Queued>,
        runtime: Handle,
    ) -> Self {
        Self {
            process,
            ids,
            redactor,
            normalizer: Mutex::new(normalizer),
            write,
            #[cfg(test)]
            answer_written: Arc::default(),
            stop_ask,
            refusals: Arc::new(tokio::sync::Semaphore::new(MAX_INBOUND)),
            effort: tokio::sync::Mutex::new(()),
            state: Mutex::new(state),
            titler: Mutex::new(titler),
            events: Mutex::new(Some(events)),
            last: Arc::default(),
            dropped: Arc::default(),
            closing: CancellationToken::new(),
            reader_done: CancellationToken::new(),
            stopped: CancellationToken::new(),
            hurry: CancellationToken::new(),
            proof: Mutex::new(None),
            runtime,
        }
    }
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `work` on its own task, so that a caller that goes away cannot leave a line half written or
/// a state half changed.
pub(super) async fn detached<T: Send + 'static>(
    work: impl std::future::Future<Output = Result<T, Error>> + Send + 'static,
) -> Result<T, Error> {
    tokio::spawn(work).await.unwrap_or_else(|_| Err(Error::new(Code::Internal, "claude session task failed")))
}

/// Forgets the waiter of a request its caller no longer waits for.
struct Waiting<'a>(&'a Shared, String);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.state().waiters.remove(&self.1);
    }
}

impl Shared {
    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub(super) fn new_id(&self) -> Result<String, Error> {
        self.ids.new_id().map_err(|_| Error::new(Code::Internal, "generate a claude request id"))
    }

    pub(super) fn closed_error(&self) -> Error {
        self.state().closed_error()
    }

    /// Waits for the write lock, but not past the close.
    pub(super) async fn writer(&self) -> Result<tokio::sync::MutexGuard<'_, ()>, Error> {
        tokio::select! {
            biased;
            () = self.closing.cancelled() => Err(self.closed_error()),
            one = self.write.lock() => Ok(one),
        }
    }

    /// Writes one line under the write lock.
    pub(super) async fn write_line(self: &Arc<Self>, line: Vec<u8>) -> Result<(), Error> {
        self.write_line_if(line, |_| Ok(())).await
    }

    /// [`Shared::write_line`] of a line that `admit` still wants once the write lock is held.
    async fn write_line_if(
        self: &Arc<Self>,
        line: Vec<u8>,
        admit: impl FnOnce(&Self) -> Result<(), Error> + Send + 'static,
    ) -> Result<(), Error> {
        let shared = Arc::clone(self);
        detached(async move {
            let _one = shared.writer().await?;
            admit(&shared)?;
            shared.process.write_line(&line).await.map_err(|error| shared.write_error(error))
        })
        .await
    }

    /// A write to a CLI that is gone is a closed session.
    pub(super) fn write_error(&self, error: Error) -> Error {
        if fugue_process::kind_of(&error) == Some(fugue_process::Kind::StdinClosed) {
            self.closed_error()
        } else {
            error
        }
    }

    /// Writes a control request under `id` and waits for its answer, at most `timeout`.
    pub(super) async fn ask(
        self: &Arc<Self>,
        id: String,
        request: &ControlRequest<'_>,
        timeout: Duration,
        what: &'static str,
    ) -> Result<Answer, Error> {
        self.ask_if(id, request, timeout, what, |_| Ok(())).await
    }

    /// [`Shared::ask`], written only when `admit` still wants it under the write lock.
    pub(super) async fn ask_if(
        self: &Arc<Self>,
        id: String,
        request: &ControlRequest<'_>,
        timeout: Duration,
        what: &'static str,
        admit: impl FnOnce(&Self) -> Result<(), Error> + Send + 'static,
    ) -> Result<Answer, Error> {
        let line = control_request(&id, request)?;
        let (send, answer) = oneshot::channel();
        {
            let mut state = self.state();
            if state.phase == Phase::Closed {
                return Err(state.closed_error());
            }
            state.waiters.insert(id.clone(), send);
        }
        let _waiting = Waiting(self, id);
        let exchange = async {
            self.write_line_if(line, admit).await?;
            answer.await.map_err(|_| self.closed_error())
        };
        tokio::select! {
            biased;
            answered = tokio::time::timeout(timeout, exchange) => answered
                .unwrap_or_else(|_| Err(Error::new(Code::DeadlineExceeded, format!("claude did not answer the {what}")))),
            () = self.closing.cancelled() => Err(self.closed_error()),
        }
    }

    /// [`Shared::ask`] under a fresh id; a refusal is an error without the vendor's text.
    pub(super) async fn request(
        self: &Arc<Self>,
        prefix: &str,
        request: &ControlRequest<'_>,
        timeout: Duration,
        what: &'static str,
    ) -> Result<Answer, Error> {
        let id = format!("{prefix}{}", self.new_id()?);
        let answer = self.ask(id, request, timeout, what).await?;
        if answer.response.subtype != "success" {
            return Err(Error::new(Code::FailedPrecondition, format!("claude refused the {what}")));
        }
        Ok(answer)
    }

    /// Queues one observation, waiting while the queue is full; gives up when the session closes.
    pub(super) async fn publish(&self, queued: Queued) {
        let Some(sender) = lock(&self.events).clone() else { return };
        // Room first: at closing, what still fits is delivered.
        tokio::select! {
            biased;
            _ = sender.send(queued) => {}
            () = self.closing.cancelled() => {}
        }
    }
}
