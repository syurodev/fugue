//! The observation queue. A live text is carried as what was appended since the last one and put
//! together on the reading side, so that the normalizer's own copy is never shared: a shared one
//! would be copied in full for every further delta.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use fugue_transcript::Kind;
use fugue_vendor_contract::{Events, Observation, Partial};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

use super::shared::{lock, Shared};
use super::start::begin_stop;

/// Live texts put together at once; the normalizer streams no more blocks than this.
const MAX_LIVE: usize = 256;

/// What was appended to one live text since `start`.
pub(super) struct Delta {
    item_id: String,
    kind: Kind,
    start: usize,
    appended: String,
    /// The locks that had dropped text when the line was read.
    dropped: u64,
}

pub(super) struct Queued {
    observation: Observation,
    delta: Option<Delta>,
}

impl Queued {
    /// Marks the live text with the locks that had dropped text when its line was read.
    pub(super) fn read_after(mut self, dropped: u64) -> Self {
        self.delta.iter_mut().for_each(|delta| delta.dropped = dropped);
        self
    }
}

/// The writing side's memory of how much of each live text was sent.
#[derive(Default)]
pub(super) struct Cursor(HashMap<String, usize>);

impl Cursor {
    /// A stream that starts under `item_id` has sent nothing yet, whatever one before it under the
    /// same id sent.
    pub(super) fn forget(&mut self, item_id: &str) {
        self.0.remove(item_id);
    }

    /// Takes the live text out of `observation`, dropping the normalizer's handle. `None` when
    /// nothing is left to tell.
    pub(super) fn queue(&mut self, mut observation: Observation) -> Option<Queued> {
        let delta = observation.partial.take().map(|partial| {
            if !self.0.contains_key(&partial.item_id) && self.0.len() >= MAX_LIVE {
                self.0.clear();
            }
            let sent = self.0.entry(partial.item_id.clone()).or_default();
            let start = if partial.text.is_char_boundary(*sent) { *sent } else { 0 };
            *sent = partial.text.len();
            let appended = partial.text.get(start..).unwrap_or_default().to_owned();
            Delta { item_id: partial.item_id, kind: partial.kind, start, appended, dropped: 0 }
        });
        // The same forgetting as the reading side, or the two would disagree on what it holds.
        if observation.turn_end.is_some() {
            self.0.clear();
        }
        for record in &observation.records {
            self.0.remove(&record.id);
        }
        (delta.is_some() || observation != Observation::default()).then_some(Queued { observation, delta })
    }
}

/// The observations of one session, in the order of the CLI's output. It ends when the stream does.
/// Dropping it stops the session: nobody would see a request of the CLI, and its turn would hang.
pub struct ClaudeEvents {
    receiver: mpsc::Receiver<Queued>,
    live: HashMap<String, Arc<String>>,
    /// What the end of the stream settled.
    last: Arc<Mutex<Option<Observation>>>,
    /// The locks that dropped text so far.
    dropped: Arc<AtomicU64>,
    session: Weak<Shared>,
}

impl Drop for ClaudeEvents {
    fn drop(&mut self) {
        if let Some(shared) = self.session.upgrade() {
            begin_stop(&shared);
        }
    }
}

impl ClaudeEvents {
    pub(super) fn new(receiver: mpsc::Receiver<Queued>, session: &Arc<Shared>) -> Self {
        let (last, dropped) = (Arc::clone(&session.last), Arc::clone(&session.dropped));
        Self { receiver, live: HashMap::new(), last, dropped, session: Arc::downgrade(session) }
    }

    /// The next observation. Drop its `partial` before the next call, or the live text is copied.
    pub async fn recv(&mut self) -> Option<Observation> {
        let Some(Queued { mut observation, delta }) = self.receiver.recv().await else { return lock(&self.last).take() };
        if let Some(delta) = delta.filter(|delta| delta.dropped == self.dropped.load(Ordering::SeqCst)) {
            if !self.live.contains_key(&delta.item_id) && self.live.len() >= MAX_LIVE {
                self.live.clear();
            }
            let text = self.live.entry(delta.item_id.clone()).or_default();
            let buffer = Arc::make_mut(text);
            buffer.truncate(delta.start);
            buffer.push_str(&delta.appended);
            observation.partial = Some(Partial { item_id: delta.item_id, kind: delta.kind, text: Arc::clone(text) });
        }
        if observation.turn_end.is_some() {
            self.live.clear();
        }
        for record in &observation.records {
            self.live.remove(&record.id);
        }
        Some(observation)
    }
}

impl Events for ClaudeEvents {
    fn next(&mut self) -> BoxFuture<'_, Option<Observation>> {
        Box::pin(self.recv())
    }

    fn forget_text(&mut self) {
        self.live.clear();
    }
}
