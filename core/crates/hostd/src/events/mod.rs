//! The topic registry behind `HostService.Subscribe`: the port of `internal/app/eventhub.go`.
//!
//! A service registers a topic and publishes to it; an unregistered topic is refused. Publishing
//! never blocks: every subscriber has a bounded queue, and one that falls behind loses
//! latest-for-key deltas or ends with `resync_required`.
//!
//! Callers: the service modules of this crate.

mod subscription;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::{Code, Error};
use futures::future::BoxFuture;

pub(crate) use subscription::Subscription;
use subscription::{Offer, Shared};

/// The catch-up ring of an ephemeral topic that does not ask for another size.
pub(crate) const DEFAULT_RING_CAP: usize = 256;
/// What one ephemeral ring may hold, whatever its length.
const RING_BYTES: usize = 16 << 20;

/// One event on one topic. The hub never looks into the payload.
///
/// An event with [`Event::latest_for_key`] carries the whole latest state of its key, so it may be
/// coalesced or dropped under pressure; the topic's owner publishes the key's final state as an
/// event without it.
#[derive(Clone)]
pub(crate) struct Event {
    pub(crate) kind: &'static str,
    pub(crate) payload: Arc<[u8]>,
    /// Set by the hub on an ephemeral topic, by the owner on a durable one.
    pub(crate) seq: u64,
    key: Option<Arc<str>>,
    live: bool,
    guard: Option<Guard>,
}

/// Looked at when the event is taken to be sent, not when it was published.
#[derive(Clone)]
struct Guard {
    open: Arc<Open>,
    /// What goes out instead once `open` says no; nothing when `None`.
    closed: Option<Arc<[u8]>>,
}

impl Event {
    pub(crate) fn new(kind: &'static str, payload: impl Into<Arc<[u8]>>) -> Self {
        Self { kind, payload: payload.into(), seq: 0, key: None, live: false, guard: None }
    }

    /// The payload leaves only while `open` holds; after that `closed` does, or nothing.
    pub(crate) fn guarded(mut self, open: Arc<Open>, closed: Option<Arc<[u8]>>) -> Self {
        self.guard = Some(Guard { open, closed });
        self
    }

    /// The event as it may be sent now.
    fn sendable(mut self) -> Option<Self> {
        if let Some(guard) = self.guard.take() {
            if !(guard.open)() {
                self.payload = guard.closed?;
            }
        }
        Some(self)
    }

    /// Marks a delta that carries the full latest state of `key`.
    pub(crate) fn latest_for_key(mut self, key: &str) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the committed sequence of a durable topic's event.
    pub(crate) fn at(mut self, seq: u64) -> Self {
        self.seq = seq;
        self
    }

    fn bytes(&self) -> usize {
        self.payload.len() + self.guard.as_ref().and_then(|guard| guard.closed.as_ref()).map_or(0, |closed| closed.len())
    }

    /// Whether `self` may take the place of `older` at the tail of a queue.
    fn replaces(&self, older: &Event) -> bool {
        self.key.is_some() && self.key == older.key
    }
}

/// The owner of a topic of committed state. `snapshot` must reflect exactly the sequence it
/// returns.
pub(crate) trait DurableTopic: Send + Sync {
    fn snapshot(&self) -> BoxFuture<'_, Result<(Vec<u8>, u64), Error>>;
    /// The events after `seq`, oldest first, or `None` when they are no longer retained, or are
    /// more than the owner will hold in memory: the subscriber then gets a snapshot.
    fn since(&self, seq: u64) -> BoxFuture<'_, Result<Option<Vec<Event>>, Error>>;
}

/// Whether what an event carries may still leave the host.
pub(crate) type Open = dyn Fn() -> bool + Send + Sync;

type SnapshotFn = dyn Fn() -> BoxFuture<'static, Result<Vec<u8>, Error>> + Send + Sync;

/// Where a client says it is in a topic.
pub(crate) struct Cursor<'a> {
    pub(crate) topic: &'a str,
    pub(crate) incarnation: &'a str,
    pub(crate) sequence: u64,
}

enum Source {
    Durable(Arc<dyn DurableTopic>),
    Ephemeral { snapshot: Arc<SnapshotFn>, ring: VecDeque<Event>, ring_bytes: usize, ring_cap: usize },
}

struct Topic {
    source: Source,
    /// Only the app client may subscribe.
    app_only: bool,
    last_seq: u64,
    subscribers: Vec<Arc<Shared>>,
}

#[derive(Default)]
struct Topics {
    by_name: HashMap<String, Topic>,
    ended: bool,
}

/// The topics of one host incarnation.
pub(crate) struct EventHub {
    incarnation: String,
    topics: Mutex<Topics>,
}

impl EventHub {
    pub(crate) fn new(incarnation: String) -> Arc<Self> {
        Arc::new(Self { incarnation, topics: Mutex::default() })
    }

    /// Lets go of every topic. A source may hold the hub, and the two then keep what they hold
    /// open: nothing to a host, which has one hub to its end, but a test makes hundreds.
    #[cfg(test)]
    pub(crate) fn forget_topics(&self) {
        // Dropped after the lock: a source may reach for the hub as it goes.
        let _forgotten = std::mem::take(&mut self.topics().by_name);
    }

    /// The incarnation the ephemeral sequences belong to.
    pub(crate) fn incarnation(&self) -> &str {
        &self.incarnation
    }

    fn topics(&self) -> MutexGuard<'_, Topics> {
        self.topics.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn register_durable(&self, name: &str, source: Arc<dyn DurableTopic>) -> Result<(), Error> {
        self.register(name, Source::Durable(source), false)
    }

    /// [`EventHub::register_durable`] for a topic only the app client may subscribe to.
    pub(crate) fn register_app_only_durable(&self, name: &str, source: Arc<dyn DurableTopic>) -> Result<(), Error> {
        self.register(name, Source::Durable(source), true)
    }

    /// `snapshot` must read memory only. It is called without the hub lock, so an event published
    /// while it runs is delivered again after the snapshot: applying it twice must be harmless.
    pub(crate) fn register_ephemeral(
        &self,
        name: &str,
        ring_cap: usize,
        snapshot: impl Fn() -> Result<Vec<u8>, Error> + Send + Sync + 'static,
    ) -> Result<(), Error> {
        self.register_ephemeral_async(name, ring_cap, move || Box::pin(std::future::ready(snapshot())))
    }

    /// [`EventHub::register_ephemeral`] for a snapshot that has to wait, on the store for one.
    pub(crate) fn register_ephemeral_async(
        &self,
        name: &str,
        ring_cap: usize,
        snapshot: impl Fn() -> BoxFuture<'static, Result<Vec<u8>, Error>> + Send + Sync + 'static,
    ) -> Result<(), Error> {
        self.register(name, Source::Ephemeral { snapshot: Arc::new(snapshot), ring: VecDeque::new(), ring_bytes: 0, ring_cap }, false)
    }

    /// [`EventHub::register_ephemeral`] for a topic only the app client may subscribe to; it is
    /// never visible without that rule.
    pub(crate) fn register_app_only(
        &self,
        name: &str,
        ring_cap: usize,
        snapshot: impl Fn() -> Result<Vec<u8>, Error> + Send + Sync + 'static,
    ) -> Result<(), Error> {
        let snapshot: Arc<SnapshotFn> = Arc::new(move || Box::pin(std::future::ready(snapshot())));
        self.register(name, Source::Ephemeral { snapshot, ring: VecDeque::new(), ring_bytes: 0, ring_cap }, true)
    }

    /// Whether only the app client may subscribe to the topic.
    pub(crate) fn is_app_only(&self, name: &str) -> bool {
        self.topics().by_name.get(name).is_some_and(|topic| topic.app_only)
    }

    fn register(&self, name: &str, source: Source, app_only: bool) -> Result<(), Error> {
        let mut topics = self.topics();
        if name.is_empty() || topics.by_name.contains_key(name) {
            return Err(Error::new(Code::Internal, "the event topic is not valid"));
        }
        topics.by_name.insert(name.to_string(), Topic { source, app_only, last_seq: 0, subscribers: Vec::new() });
        Ok(())
    }

    /// Delivers one event without blocking. A durable event at or below the last published
    /// sequence means commits and publishes have diverged: it is not sent, and the subscribers
    /// resynchronize.
    pub(crate) fn publish(&self, name: &str, mut event: Event) -> Result<(), Error> {
        let invalid = || Error::new(Code::Internal, "the event topic is not valid");
        let mut topics = self.topics();
        let topic = topics.by_name.get_mut(name).ok_or_else(invalid)?;
        match &mut topic.source {
            Source::Durable(_) => {
                if event.seq == 0 {
                    return Err(invalid());
                }
                if event.seq <= topic.last_seq {
                    topic.subscribers.iter().for_each(|s| s.resync());
                    return Ok(());
                }
                topic.last_seq = event.seq;
            }
            Source::Ephemeral { ring, ring_bytes, ring_cap, .. } => {
                topic.last_seq += 1;
                event.seq = topic.last_seq;
                append_ring(ring, ring_bytes, *ring_cap, event.clone());
            }
        }
        offer_all(&topic.subscribers, &event);
        Ok(())
    }

    /// Sends a durable topic's subscribers transient state that is not part of its sequence.
    pub(crate) fn publish_live(&self, name: &str, mut event: Event) {
        let topics = self.topics();
        if let Some(topic) = topics.by_name.get(name) {
            if matches!(topic.source, Source::Durable(_)) {
                event.live = true;
                offer_all(&topic.subscribers, &event);
            }
        }
    }

    /// The last sequence published on a topic; 0 for one that is unknown.
    pub(crate) fn sequence(&self, name: &str) -> u64 {
        self.topics().by_name.get(name).map_or(0, |topic| topic.last_seq)
    }

    /// Forgets the catch-up ring of an ephemeral topic: a client that resumes gets a snapshot.
    pub(crate) fn clear_ring(&self, name: &str) {
        if let Some(Source::Ephemeral { ring, ring_bytes, .. }) = self.topics().by_name.get_mut(name).map(|topic| &mut topic.source) {
            ring.clear();
            *ring_bytes = 0;
        }
    }

    /// Removes a topic and ends its subscribers with `resync_required`.
    #[allow(dead_code)]
    pub(crate) fn unregister(&self, name: &str) -> bool {
        let removed = self.topics().by_name.remove(name);
        removed.inspect(|topic| topic.subscribers.iter().for_each(|s| s.resync())).is_some()
    }

    /// Ends a topic's subscribers with `resync_required`.
    pub(crate) fn resync(&self, name: &str) -> bool {
        let topics = self.topics();
        topics.by_name.get(name).inspect(|topic| topic.subscribers.iter().for_each(|s| s.resync())).is_some()
    }

    /// Ends every subscription cleanly and refuses new ones.
    pub(crate) fn end_streams(&self) {
        let mut topics = self.topics();
        topics.ended = true;
        topics.by_name.values().flat_map(|t| &t.subscribers).for_each(|s| s.end());
    }

    /// Registers the subscriber before the snapshot or catch-up is taken, so that nothing
    /// published meanwhile is lost. Dropping the future or the subscription unsubscribes.
    pub(crate) async fn subscribe(self: &Arc<Self>, name: &str, cursor: Option<Cursor<'_>>) -> Result<Subscription, Error> {
        let (mut subscription, seed) = self.enrol(name, cursor.as_ref())?;
        match seed {
            Seed::Events { pending, from } => subscription.start(pending, None, from),
            Seed::Ephemeral { snapshot, seq } => {
                let state = snapshot().await?;
                subscription.start(Vec::new(), Some(state), seq);
            }
            Seed::Durable { source, from } => {
                let missed = match from {
                    Some(seq) => source.since(seq).await.map_err(internal)?.map(|events| (events, seq)),
                    None => None,
                };
                match missed {
                    Some((events, seq)) => subscription.start(events, None, seq),
                    None => {
                        let (state, seq) = source.snapshot().await.map_err(internal)?;
                        subscription.start(Vec::new(), Some(state), seq);
                    }
                }
            }
        }
        Ok(subscription)
    }

    fn enrol(self: &Arc<Self>, name: &str, cursor: Option<&Cursor<'_>>) -> Result<(Subscription, Seed), Error> {
        let mut topics = self.topics();
        if topics.ended {
            return Err(Error::new(Code::Unavailable, "the host is shutting down"));
        }
        let topic = topics
            .by_name
            .get_mut(name)
            .ok_or_else(|| Error::new(Code::PermissionDenied, "the topic is not available to this principal"))?;
        if cursor.is_some_and(|c| c.topic != name) {
            return Err(Error::new(Code::InvalidArgument, "the cursor names a different topic"));
        }
        let seed = match &topic.source {
            // The durable sequence lives in the store: the cursor's incarnation is ignored.
            Source::Durable(source) => Seed::Durable { source: Arc::clone(source), from: cursor.map(|c| c.sequence) },
            Source::Ephemeral { snapshot, ring, .. } => {
                let oldest = ring.front().map_or(topic.last_seq + 1, |e| e.seq);
                let resume = cursor.filter(|c| {
                    c.incarnation == self.incarnation && c.sequence <= topic.last_seq && c.sequence.saturating_add(1) >= oldest
                });
                match resume {
                    Some(c) => Seed::Events { pending: ring.iter().filter(|e| e.seq > c.sequence).cloned().collect(), from: c.sequence },
                    None => Seed::Ephemeral { snapshot: Arc::clone(snapshot), seq: topic.last_seq },
                }
            }
        };
        let shared = Arc::new(Shared::default());
        topic.subscribers.push(Arc::clone(&shared));
        Ok((Subscription::new(Arc::clone(self), name.to_string(), shared), seed))
    }

    fn remove(&self, name: &str, shared: &Arc<Shared>) {
        if let Some(topic) = self.topics().by_name.get_mut(name) {
            topic.subscribers.retain(|s| !Arc::ptr_eq(s, shared));
        }
    }

    #[cfg(test)]
    fn subscribers(&self, name: &str) -> usize {
        self.topics().by_name.get(name).map_or(0, |t| t.subscribers.len())
    }
}

enum Seed {
    Events { pending: Vec<Event>, from: u64 },
    Ephemeral { snapshot: Arc<SnapshotFn>, seq: u64 },
    Durable { source: Arc<dyn DurableTopic>, from: Option<u64> },
}

/// An owner's failure to answer is not the subscriber's business.
fn internal(err: Error) -> Error {
    Error::wrap(Code::Internal, "read the event topic", err)
}

fn offer_all(subscribers: &[Arc<Shared>], event: &Event) {
    for subscriber in subscribers {
        // What was done with it only matters to the tests.
        let _: Offer = subscriber.offer(event);
    }
}

/// The ring stays a suffix of the published sequence: only its oldest entries are dropped, or its
/// newest is replaced by a later state of the same key.
fn append_ring(ring: &mut VecDeque<Event>, bytes: &mut usize, cap: usize, event: Event) {
    if ring.back().is_some_and(|tail| event.replaces(tail)) {
        if let Some(tail) = ring.pop_back() {
            *bytes -= tail.bytes();
        }
    }
    *bytes += event.bytes();
    ring.push_back(event);
    while ring.len() > cap || (*bytes > RING_BYTES && ring.len() > 1) {
        if let Some(oldest) = ring.pop_front() {
            *bytes -= oldest.bytes();
        }
    }
}

#[cfg(test)]
#[path = "../tests/events.rs"]
mod tests;
