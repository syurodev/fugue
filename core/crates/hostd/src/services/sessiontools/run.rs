//! What one run of a session may have going at once, and what closes its memory writes. It is kept
//! with the run's token and goes with it.

use std::future::Future;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::Code;
use fugue_rpc::{RpcError, RpcResult};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::rpc::denied;

/// The calls of one run that work at once: each may hold the database, which every session and
/// the app share.
pub(crate) const RUNNING: usize = 2;
/// The calls that may wait behind them.
pub(crate) const WAITING: usize = 16;
/// The heavy commands of one run that wait or hold a slot at once, so that a session cannot queue
/// up before everyone else without end.
pub(crate) const HEAVY: usize = 8;
/// Memory writes the user denied one after the other before the run is asked nothing more.
const DENIALS: u32 = 3;
/// Writes holding a protected value before the run writes no more.
const PROTECTED: u32 = 3;
/// The looks at images in one turn: a model that keeps asking is told to stop, and the next turn
/// starts anew.
pub(crate) const VIEWS: u32 = 100;

/// A place among the running calls of a run; a clone of it is the same place.
pub(super) type Slot = Arc<OwnedSemaphorePermit>;

pub(crate) struct RunLimits {
    slots: Arc<Semaphore>,
    waiting: AtomicUsize,
    denials: AtomicU32,
    history_denials: AtomicU32,
    protected: AtomicU32,
    heavy: AtomicUsize,
    /// The turn of the last look at an image, and the looks in it.
    views: Mutex<(String, u32)>,
}

impl Default for RunLimits {
    fn default() -> Self {
        let slots = Arc::new(Semaphore::new(RUNNING));
        let (waiting, denials, history_denials, protected, heavy) = Default::default();
        Self { slots, waiting, denials, history_denials, protected, heavy, views: Mutex::default() }
    }
}

/// A place in the queue, given back also when the wait is dropped.
struct Place<'a>(&'a AtomicUsize);

impl<'a> Place<'a> {
    fn take(waiting: &'a AtomicUsize) -> RpcResult<Self> {
        match waiting.try_update(Ordering::SeqCst, Ordering::SeqCst, |at| (at < WAITING).then_some(at + 1)) {
            Ok(_) => Ok(Self(waiting)),
            Err(_) => Err(busy()),
        }
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One of the heavy commands of a run, given back when dropped.
pub(super) struct HeavyPlace(Arc<RunLimits>);

impl Drop for HeavyPlace {
    fn drop(&mut self) {
        self.0.heavy.fetch_sub(1, Ordering::SeqCst);
    }
}

fn busy() -> RpcError {
    denied(Code::Unavailable, "too many tool calls of this session are running")
}

impl RunLimits {
    pub(super) async fn slot(&self) -> RpcResult<Slot> {
        if let Ok(permit) = Arc::clone(&self.slots).try_acquire_owned() {
            return Ok(Arc::new(permit));
        }
        let _place = Place::take(&self.waiting)?;
        let permit = Arc::clone(&self.slots).acquire_owned().await.map_err(|_| busy())?;
        Ok(Arc::new(permit))
    }

    /// Counts one look at an image in `turn`; `false` past the bound of the turn.
    pub(crate) fn view(&self, turn: &str) -> bool {
        let mut views = self.views.lock().unwrap_or_else(PoisonError::into_inner);
        if views.0 != turn {
            *views = (turn.to_owned(), 0);
        }
        views.1 = views.1.saturating_add(1);
        views.1 <= VIEWS
    }

    /// A place for a heavy command, which is none of the call places above: it may be held for as
    /// long as a build runs.
    pub(super) fn heavy(self: &Arc<Self>) -> RpcResult<HeavyPlace> {
        match self.heavy.try_update(Ordering::SeqCst, Ordering::SeqCst, |at| (at < HEAVY).then_some(at + 1)) {
            Ok(_) => Ok(HeavyPlace(Arc::clone(self))),
            Err(_) => Err(denied(Code::Unavailable, "too many heavy commands of this session are waiting or running")),
        }
    }

    /// The place of a call that comes from its card. It waits without counting against the queue,
    /// so that a write the user allowed is never refused for want of room; a session has one card
    /// open at a time.
    pub(super) async fn slot_after_card(&self) -> RpcResult<Slot> {
        let permit = Arc::clone(&self.slots).acquire_owned().await.map_err(|_| busy())?;
        Ok(Arc::new(permit))
    }

    /// Why this run writes no memory any more, if it does not.
    pub(super) fn writes_closed(&self) -> Option<&'static str> {
        if self.protected.load(Ordering::SeqCst) >= PROTECTED {
            return Some("memory writes are closed for this session: too many entries held a protected value");
        }
        (self.denials.load(Ordering::SeqCst) >= DENIALS)
            .then_some("the user denied the last memory writes: no more are asked about until they send a message")
    }

    pub(super) fn write_denied(&self) {
        self.denials.fetch_add(1, Ordering::SeqCst);
    }

    /// An allowed write resets the memory-write denial counter without clearing history denials.
    pub(crate) fn write_allowed(&self) {
        self.denials.store(0, Ordering::SeqCst);
    }

    /// A message of the user starts both denial counters anew.
    pub(crate) fn user_spoke(&self) {
        self.denials.store(0, Ordering::SeqCst);
        self.history_denials.store(0, Ordering::SeqCst);
    }

    /// True after three consecutive denials of full query-history cards until the user speaks.
    pub(super) fn history_closed(&self) -> bool {
        self.history_denials.load(Ordering::SeqCst) >= DENIALS
    }

    pub(super) fn history_denied(&self) {
        self.history_denials.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn history_allowed(&self) {
        self.history_denials.store(0, Ordering::SeqCst);
    }

    /// True for the refusal that closes the writes of the run.
    pub(super) fn protected_refused(&self) -> bool {
        self.protected.fetch_add(1, Ordering::SeqCst) + 1 == PROTECTED
    }

    #[cfg(test)]
    pub(crate) fn free(&self) -> usize {
        self.slots.available_permits()
    }

    #[cfg(test)]
    pub(crate) fn heavy_held(&self) -> usize {
        self.heavy.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }
}

/// Runs `job` to its end on a task of its own, which holds the place until then: a caller that
/// stops waiting does not free the place while the database still works for it.
pub(super) async fn held<T: Send + 'static>(slot: &Slot, job: impl Future<Output = T> + Send + 'static) -> RpcResult<T> {
    let slot = Arc::clone(slot);
    let task = tokio::spawn(async move {
        let _slot = slot;
        job.await
    });
    task.await.map_err(|_| denied(Code::Internal, "the tool call failed"))
}
