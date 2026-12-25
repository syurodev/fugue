//! One client's view of one topic: an optional snapshot, the catch-up events, then the live queue.
//! The port of `internal/app/subscription.go`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

use super::{Event, EventHub};

/// The events a subscriber may have waiting.
const QUEUE_CAP: usize = 512;
/// The bytes it may have waiting; one larger event alone is still queued.
const QUEUE_BYTES: usize = 32 << 20;

/// What a queue did with one event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Offer {
    Queued,
    Coalesced,
    Dropped,
    Overflow,
    Gone,
}

#[derive(Default)]
struct Queue {
    events: VecDeque<Event>,
    bytes: usize,
    /// The stream ends cleanly: the host is draining.
    ended: bool,
    /// The stream ends with `resync_required`.
    resync: bool,
}

/// What the publisher and the subscriber share.
#[derive(Default)]
pub(super) struct Shared {
    queue: Mutex<Queue>,
    wake: Notify,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Never blocks. A full queue drops a latest-for-key delta and otherwise ends the stream, so
    /// that no other event is lost silently.
    pub(super) fn offer(&self, event: &Event) -> Offer {
        let mut queue = self.queue();
        if queue.ended || queue.resync {
            return Offer::Gone;
        }
        let outcome = if queue.events.back().is_some_and(|tail| event.replaces(tail)) {
            if let Some(tail) = queue.events.pop_back() {
                queue.bytes -= tail.bytes();
            }
            Offer::Coalesced
        } else if queue.events.len() >= QUEUE_CAP || (!queue.events.is_empty() && queue.bytes + event.bytes() > QUEUE_BYTES) {
            if event.key.is_some() {
                return Offer::Dropped;
            }
            queue.resync = true;
            drop(queue);
            self.wake.notify_one();
            return Offer::Overflow;
        } else {
            Offer::Queued
        };
        queue.bytes += event.bytes();
        queue.events.push_back(event.clone());
        drop(queue);
        self.wake.notify_one();
        outcome
    }

    pub(super) fn resync(&self) {
        self.queue().resync = true;
        self.wake.notify_one();
    }

    pub(super) fn end(&self) {
        self.queue().ended = true;
        self.wake.notify_one();
    }
}

/// The stream of one subscriber. It has one consumer.
pub(crate) struct Subscription {
    hub: Arc<EventHub>,
    topic: String,
    shared: Arc<Shared>,
    pending: VecDeque<Event>,
    snapshot: Option<(Vec<u8>, u64)>,
    last_sent: u64,
    resync_required: bool,
}

impl Subscription {
    pub(super) fn new(hub: Arc<EventHub>, topic: String, shared: Arc<Shared>) -> Self {
        Self { hub, topic, shared, pending: VecDeque::new(), snapshot: None, last_sent: 0, resync_required: false }
    }

    pub(super) fn start(&mut self, pending: Vec<Event>, snapshot: Option<Vec<u8>>, seq: u64) {
        self.pending = pending.into();
        self.snapshot = snapshot.map(|state| (state, seq));
        self.last_sent = seq;
    }

    /// The state to send first and its sequence; `None` when the cursor was caught up instead.
    pub(crate) fn take_snapshot(&mut self) -> Option<(Vec<u8>, u64)> {
        self.snapshot.take()
    }

    /// The next event in sequence order; `None` once the stream has ended.
    pub(crate) async fn next(&mut self) -> Option<Event> {
        loop {
            while let Some(event) = self.pop() {
                if !event.live {
                    if event.seq <= self.last_sent {
                        continue;
                    }
                    self.last_sent = event.seq;
                }
                if let Some(event) = event.sendable() {
                    return Some(event);
                }
            }
            {
                let queue = self.shared.queue();
                // Looked at again under the lock: an event may have arrived since `pop`.
                if !queue.events.is_empty() {
                    continue;
                }
                if queue.ended || queue.resync {
                    self.resync_required = !queue.ended;
                    return None;
                }
            }
            self.shared.wake.notified().await;
        }
    }

    fn pop(&mut self) -> Option<Event> {
        if let Some(event) = self.pending.pop_front() {
            return Some(event);
        }
        let mut queue = self.shared.queue();
        let event = queue.events.pop_front()?;
        queue.bytes -= event.bytes();
        Some(event)
    }

    /// Whether the client must drop its state and subscribe again. Set once `next` gave `None`.
    pub(crate) fn resync_required(&self) -> bool {
        self.resync_required
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.hub.remove(&self.topic, &self.shared);
    }
}
