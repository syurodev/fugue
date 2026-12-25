//! The group-commit queue. One task hands the storage thread everything that is queued when the
//! thread is free; a lone append is committed at once.

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::supervise::Supervisor;
use fugue_storage::Store;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio_util::sync::CancellationToken;

use crate::batch;
use crate::store::{Context, VendorStore};
use crate::types::Event;
use crate::validate;

/// Appends that may wait; further callers wait for a place. Also the largest batch.
pub(crate) const QUEUE: usize = 64;

/// One queued append. Its events are normalised and valid.
pub(crate) struct Pending {
    pub(crate) session_id: String,
    pub(crate) expected: i64,
    pub(crate) events: Vec<Event>,
    pub(crate) reply: oneshot::Sender<Result<i64, Error>>,
}

pub(crate) struct Writer {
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
        Ok(Self { queue, supervisor })
    }

    pub(crate) async fn close(&self, deadline: Duration) -> Result<(), Error> {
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
                let mut requests = vec![first];
                // Only this task locks the queue otherwise, and it is waiting for this call.
                if let Ok(mut queue) = queued.try_lock() {
                    while requests.len() < QUEUE {
                        let Ok(next) = queue.try_recv() else { break };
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
    pub async fn append_batch(&self, session_id: &str, expected: i64, mut events: Vec<Event>) -> Result<i64, Error> {
        if events.is_empty() {
            return Err(crate::error::invalid("events required"));
        }
        events.iter_mut().try_for_each(validate::event)?;
        let (reply, outcome) = oneshot::channel();
        let pending = Pending { session_id: session_id.to_owned(), expected, events, reply };
        self.writer.queue.send(pending).await.map_err(|_| Error::new(Code::Unavailable, "the vendor store is closed"))?;
        outcome.await.map_err(|_| Error::new(Code::Unavailable, "the append did not report its outcome"))?
    }
}
