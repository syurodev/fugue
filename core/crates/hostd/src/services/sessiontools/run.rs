//! What one run of a session may have going at once, and what closes its memory writes. It is kept
//! with the run's token and goes with it.

use std::future::Future;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_rpc::{RpcError, RpcResult};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::rpc::denied;

/// The calls of one run that work at once: each may hold the database, which every session and
/// the app share.
pub(crate) const RUNNING: usize = 2;
/// The calls that may wait behind them.
pub(crate) const WAITING: usize = 16;
/// Memory writes the user denied one after the other before the run is asked nothing more.
const DENIALS: u32 = 3;
/// Writes holding a protected value before the run writes no more.
const PROTECTED: u32 = 3;

/// A place among the running calls of a run; a clone of it is the same place.
pub(super) type Slot = Arc<OwnedSemaphorePermit>;

pub(crate) struct RunLimits {
    slots: Arc<Semaphore>,
    waiting: AtomicUsize,
    denials: AtomicU32,
    protected: AtomicU32,
}

impl Default for RunLimits {
    fn default() -> Self {
        let slots = Arc::new(Semaphore::new(RUNNING));
        Self { slots, waiting: AtomicUsize::new(0), denials: AtomicU32::new(0), protected: AtomicU32::new(0) }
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

    /// An allowed write or a message of the user starts the count of denials anew.
    pub(super) fn user_spoke(&self) {
        self.denials.store(0, Ordering::SeqCst);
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
