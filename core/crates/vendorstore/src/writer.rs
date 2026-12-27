//! The group-commit queue. One task hands the storage thread everything that is queued when the
//! thread is free; a lone append is committed at once.

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::supervise::Supervisor;
use fugue_storage::Store;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio_util::sync::CancellationToken;

use crate::batch;
use crate::store::{Context, VendorStore};
use crate::types::{Appended, Event};
use crate::validate;

/// Appends that may wait; further callers wait for a place. Also the largest batch.
pub(crate) const QUEUE: usize = 64;
/// A batch takes no further request once it holds this much plaintext: the storage thread, and a
/// vault lock waiting for the commit, are held for as long as the batch takes.
const MAX_BATCH_BYTES: usize = 8 << 20;

/// One queued append. Its events are normalised and valid.
pub(crate) struct Pending {
    pub(crate) session_id: String,
    pub(crate) expected: i64,
    pub(crate) events: Vec<Event>,
    /// Whether the rows of the events' items are read back in the same transaction.
    pub(crate) rows: bool,
    pub(crate) reply: oneshot::Sender<Result<Appended, Error>>,
}

impl Pending {
    fn plaintext_bytes(&self) -> usize {
        self.events.iter().map(Event::plaintext_bytes).sum()
    }
}

pub(crate) struct Writer {
    /// Set as soon as a close starts, before the task has closed the queue.
    closing: AtomicBool,
    queue: mpsc::Sender<Pending>,
    supervisor: Supervisor,
}

impl Writer {
    pub(crate) fn start(store: Arc<Store>, context: Arc<Context>) -> Result<Self, Error> {
        let (queue, waiting) = mpsc::channel(QUEUE);
        // A failed batch is reported to its callers; the task itself only ends at shutdown.
        let supervisor = Supervisor::new(&CancellationToken::new(), NonZeroUsize::MIN, |_, _| {});
        // The task is stopped through the supervisor, so its handle is not kept.
        supervisor.spawn("vendor-writer", move |stop| write(store, context, waiting, stop))?;
        Ok(Self { closing: AtomicBool::new(false), queue, supervisor })
    }

    pub(crate) async fn close(&self, deadline: Duration) -> Result<(), Error> {
        self.closing.store(true, Ordering::SeqCst);
        self.supervisor.shutdown(deadline).await
    }
}

async fn write(store: Arc<Store>, context: Arc<Context>, waiting: mpsc::Receiver<Pending>, stop: CancellationToken) -> Result<(), Error> {
    let waiting = Arc::new(Mutex::new(waiting));
    let mut closing = false;
    loop {
        let mut queue = waiting.lock().await;
        let first = tokio::select! {
            biased;
            () = stop.cancelled(), if !closing => {
                // Nothing new gets in; what is queued is still received.
                queue.close();
                closing = true;
                continue;
            }
            first = queue.recv() => first,
        };
        drop(queue);
        let Some(first) = first else { return Ok(()) };
        let (context, queued) = (Arc::clone(&context), Arc::clone(&waiting));
        // A call that fails drops the requests, and their callers are told.
        let _ = store
            .call(move |conn| {
                let mut bytes = first.plaintext_bytes();
                let mut requests = vec![first];
                // Only this task locks the queue otherwise, and it is waiting for this call.
                if let Ok(mut queue) = queued.try_lock() {
                    while requests.len() < QUEUE && bytes < MAX_BATCH_BYTES {
                        let Ok(next) = queue.try_recv() else { break };
                        bytes += next.plaintext_bytes();
                        requests.push(next);
                    }
                }
                batch::commit(conn, &context, requests);
                Ok(())
            })
            .await;
    }
}

impl VendorStore {
    /// Records one event after `expected` and returns its sequence.
    pub async fn append(&self, session_id: &str, expected: i64, event: Event) -> Result<i64, Error> {
        self.append_batch(session_id, expected, vec![event]).await
    }

    /// Records the events with sequences `expected + 1` onwards, all or none, and returns the last
    /// one. It returns only once they are durable.
    ///
    /// Dropping the future before the writer takes the request cancels it; afterwards it runs to
    /// its end and may commit, so the outcome of a dropped or timed out append is unknown.
    pub async fn append_batch(&self, session_id: &str, expected: i64, events: Vec<Event>) -> Result<i64, Error> {
        Ok(self.queue(session_id, expected, events, false).await?.sequence)
    }

    /// [`VendorStore::append_batch`] that also returns the row of each item event, read in the
    /// transaction that wrote it: what [`VendorStore::stored_item`] would have said right after
    /// that event had it been appended alone.
    pub async fn append_items(&self, session_id: &str, expected: i64, events: Vec<Event>) -> Result<Appended, Error> {
        self.queue(session_id, expected, events, true).await
    }

    async fn queue(&self, session_id: &str, expected: i64, mut events: Vec<Event>, rows: bool) -> Result<Appended, Error> {
        if events.is_empty() {
            return Err(crate::error::invalid("events required"));
        }
        events.iter_mut().try_for_each(validate::event)?;
        let (reply, outcome) = oneshot::channel();
        let pending = Pending { session_id: session_id.to_owned(), expected, events, rows, reply };
        let closed = || Error::new(Code::Unavailable, "the vendor store is closed");
        if self.writer.closing.load(Ordering::SeqCst) {
            return Err(closed());
        }
        self.writer.queue.send(pending).await.map_err(|_| closed())?;
        outcome.await.map_err(|_| Error::new(Code::Unavailable, "the append did not report its outcome"))?
    }
}
