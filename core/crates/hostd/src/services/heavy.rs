//! The heavy-command slots of the host (§7): one set for local clients and sessions, and the one
//! way a slot is waited for, held and given back. The port of `heavySemaphore` and
//! `acquireAndHoldHeavySlot`.
//!
//! As the Go host: there are `host.heavy_commands` slots, else one per four processors. A slot is
//! held for `host.heavy_slot_max_hold_seconds` at most, which the Go host is configured with and
//! never starts its timer for. Both are read anew for every grant.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_rpc::{BoxEventStream, RpcError, RpcResult};
use futures::future::{pending, BoxFuture};
use futures::{stream, FutureExt};
use tokio::sync::{oneshot, Notify};

use super::Core;
use crate::config::LogLevel;
use crate::errors::rpc_error;
use crate::log::HostLogger;
use crate::state::HostState;

const HELD_TOO_LONG: &str = "heavy command slot hold limit exceeded";
/// A grant is one flag.
pub(crate) const SEND_MAX_BYTES: usize = 1024;

/// `host.heavy_commands` and `host.heavy_slot_max_hold_seconds`, as they are configured now.
pub(crate) type Configured = Box<dyn Fn() -> BoxFuture<'static, RpcResult<(i64, i64)>> + Send + Sync>;

/// Resolves when a holder, or a waiter, must give up, with what a waiter is refused with.
pub(crate) type Lost = BoxFuture<'static, RpcError>;

/// For a holder that only its connection and the host end.
pub(crate) fn never_lost() -> Lost {
    pending().boxed()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stopping() -> RpcError {
    rpc_error(&Error::new(Code::Unavailable, "host is shutting down"))
}

/// One slot per four processors, at least one.
fn per_processors() -> usize {
    std::thread::available_parallelism().map_or(1, |cores| (cores.get() / 4).max(1))
}

pub(crate) struct HeavySlots {
    configured: Configured,
    state: Arc<HostState>,
    logger: Arc<HostLogger>,
    /// Held by the one waiter that takes the next free slot, so that they are served in order.
    turn: tokio::sync::Mutex<()>,
    in_use: Mutex<usize>,
    freed: Notify,
}

/// One slot taken; dropping it gives it back.
struct Slot(Arc<HeavySlots>);

impl Drop for Slot {
    fn drop(&mut self) {
        *lock(&self.0.in_use) -= 1;
        // Kept for the waiter whose turn it is, should it not wait yet.
        self.0.freed.notify_one();
    }
}

/// A slot granted and not yet answered.
pub(crate) struct Granted {
    slot: Slot,
    most: Option<Duration>,
}

impl HeavySlots {
    pub(crate) fn new(configured: Configured, state: Arc<HostState>, logger: Arc<HostLogger>) -> Arc<Self> {
        Arc::new(Self { configured, state, logger, turn: tokio::sync::Mutex::new(()), in_use: Mutex::new(0), freed: Notify::new() })
    }

    /// The slots of a host, under its global configuration.
    pub(crate) fn of(core: &Core) -> Arc<Self> {
        let workspaces = Arc::clone(&core.workspaces);
        let configured: Configured = Box::new(move || Arc::clone(&workspaces).heavy_limits().boxed());
        Self::new(configured, Arc::clone(&core.state), Arc::clone(&core.logger))
    }

    /// Waits for a slot, unless the host stops or `lost` resolves first. Dropping the wait takes
    /// nothing.
    pub(crate) async fn acquire(self: &Arc<Self>, lost: &mut Lost) -> RpcResult<Granted> {
        let mut stops = self.state.stream_end_rx();
        if *stops.borrow() {
            return Err(stopping());
        }
        let granted = tokio::select! {
            biased;
            _ = stops.changed() => return Err(stopping()),
            refused = &mut *lost => return Err(refused),
            granted = self.next_free() => granted?,
        };
        // The end of the host frees the held slots: a waiter can take one before it is woken for
        // the end, so look again now that it has the slot.
        match *self.state.stream_end_rx().borrow() {
            true => Err(stopping()),
            false => Ok(granted),
        }
    }

    async fn next_free(self: &Arc<Self>) -> RpcResult<Granted> {
        // Has the one whose turn it is read the configuration again: a caller is how a raised
        // number of slots reaches those who wait.
        self.freed.notify_one();
        let _turn = self.turn.lock().await;
        loop {
            let (commands, seconds) = (self.configured)().await?;
            let slots = usize::try_from(commands).ok().filter(|slots| *slots > 0).unwrap_or_else(per_processors);
            {
                let mut in_use = lock(&self.in_use);
                if *in_use < slots {
                    *in_use += 1;
                    let most = u64::try_from(seconds).ok().filter(|seconds| *seconds > 0).map(Duration::from_secs);
                    return Ok(Granted { slot: Slot(Arc::clone(self)), most });
                }
            }
            self.freed.notified().await;
        }
    }

    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        *lock(&self.in_use)
    }
}

impl Granted {
    /// The answer of `AcquireHeavySlot`: `grant`, then nothing until the slot is taken away: the
    /// host stops, `lost` resolves or the slot was held for its limit. Dropping the stream gives it
    /// back too. A task of its own does all of this, so that a peer which reads nothing holds a
    /// slot no longer than another. A slot taken away before the grant is read is not granted: the
    /// stream refuses with why it was taken.
    pub(crate) fn stream<T: Send + 'static>(self, grant: T, lost: Lost) -> BoxEventStream<T> {
        let Self { slot, most } = self;
        let (kept, gone) = oneshot::channel::<()>();
        let (released, ended) = oneshot::channel::<()>();
        // Why the slot was taken away, set before it is free for another.
        let taken = Arc::new(OnceLock::new());
        let why = Arc::clone(&taken);
        let mut stops = slot.0.state.stream_end_rx();
        let logger = Arc::clone(&slot.0.logger);
        tokio::spawn(async move {
            let too_long = async {
                match most {
                    Some(most) => tokio::time::sleep(most).await,
                    None => pending().await,
                }
            };
            let stopped = async move {
                let _ = stops.wait_for(|stop| *stop).await;
            };
            let refused = tokio::select! {
                () = stopped => Some(stopping()),
                refused = lost => Some(refused),
                () = too_long => {
                    logger.log(LogLevel::Warn, HELD_TOO_LONG);
                    Some(rpc_error(&Error::new(Code::Unavailable, HELD_TOO_LONG)))
                }
                _ = gone => None,
            };
            if let Some(refused) = refused {
                let _ = why.set(refused);
            }
            drop(slot);
            let _ = released.send(());
        });
        Box::pin(stream::unfold((Some(grant), Some((ended, kept))), move |(grant, holding)| {
            let taken = Arc::clone(&taken);
            async move {
                if let Some(grant) = grant {
                    return Some(match taken.get() {
                        Some(refused) => (Err(RpcError::clone(refused)), (None, None)),
                        None => (Ok(grant), (None, holding)),
                    });
                }
                let (ended, kept) = holding?;
                let _ = ended.await;
                drop(kept);
                None
            }
        }))
    }
}

#[cfg(test)]
#[path = "../tests/heavy.rs"]
mod tests;
