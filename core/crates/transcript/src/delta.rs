//! Live views of items that are still streaming: each update replaces the pending content of its item,
//! and at most 30 views a second are published for one session. Completed items take the durable
//! path, so their pending content is dropped.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::supervise::{Supervisor, Task};
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::item::Kind;
use crate::text::opaque_debug;
use crate::view::{build_view, Redactor, View, ViewKind};

/// The full current display state of one item. A client drops one whose `base_revision` is lower
/// than the durable revision it holds.
pub struct Delta {
    /// The item.
    pub item_id: String,
    /// The durable revision this view builds on.
    pub base_revision: u64,
    /// The recorded item's kind.
    pub kind: Kind,
    /// What to show.
    pub view: View,
}

opaque_debug!(Delta, DeltaCoalescer);

/// Receives ephemeral views, latest for each item. It must not block.
pub trait DeltaSink: Send + Sync {
    /// Takes one view.
    fn publish(&self, delta: Delta);
}

/// Items with content waiting to be published. The oldest is dropped past this.
const MAX_PENDING: usize = 1024;
/// Completed items remembered so a late update cannot bring one back. The oldest is forgotten past
/// this.
const MAX_COMPLETED: usize = 1 << 16;
/// One thirtieth of a second, rounded up.
const PACE: Duration = Duration::from_nanos(1_000_000_000 / 30 + 1);

struct Pending {
    base_revision: u64,
    kind: ViewKind,
    item_kind: Kind,
    content: String,
}

#[derive(Default)]
struct State {
    pending: HashMap<String, Pending>,
    order: VecDeque<String>,
    completed: HashMap<String, u64>,
    completed_order: VecDeque<String>,
    closing: bool,
    /// How the publisher failed; `None` while it runs and after it ends well.
    failure: Option<Code>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Notify,
    /// Cancelled when the publisher has ended: nothing is published after.
    ended: CancellationToken,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Says how the publisher ended, however it did: returned, failed, panicked or was dropped.
struct Ending {
    shared: Arc<Shared>,
    outcome: Option<Result<(), Code>>,
}

impl Drop for Ending {
    fn drop(&mut self) {
        let failure = match self.outcome {
            Some(outcome) => outcome.err(),
            None if std::thread::panicking() => Some(Code::Internal),
            None => Some(Code::Canceled),
        };
        self.shared.state().failure = failure;
        self.shared.ended.cancel();
    }
}

/// Publishes the views of one session.
pub struct DeltaCoalescer {
    shared: Arc<Shared>,
    task: Task,
}

impl DeltaCoalescer {
    /// Starts the publisher as a task of `supervisor`.
    pub fn new(supervisor: &Supervisor, sink: Arc<dyn DeltaSink>, redactor: Arc<dyn Redactor>) -> Result<Self, Error> {
        let shared = Arc::new(Shared::default());
        let ending = Ending { shared: Arc::clone(&shared), outcome: None };
        let task = supervisor.spawn("transcript-deltas", move |stop| async move {
            let mut ending = ending;
            let result = run(Arc::clone(&ending.shared), stop, sink, redactor).await;
            ending.outcome = Some(result.as_ref().map(drop).map_err(Error::code));
            result
        })?;
        Ok(Self { shared, task })
    }

    /// [`DeltaCoalescer::update`] for a text that only grows while it streams: what was appended
    /// to the pending content is copied, not the whole text for every delta. The text is copied in
    /// full only when nothing is pending, so at most once for each view that is published.
    pub fn grow(&self, id: &str, base_revision: u64, kind: ViewKind, item_kind: Kind, text: &str) {
        let mut state = self.shared.state();
        if let Some(pending) = state.pending.get_mut(id) {
            if pending.base_revision == base_revision && pending.kind == kind && continues(&pending.content, text) {
                let held = pending.content.len();
                pending.content.push_str(text.get(held..).unwrap_or_default());
                drop(state);
                self.shared.wake.notify_one();
                return;
            }
        }
        drop(state);
        self.update(id, base_revision, kind, item_kind, text.to_owned());
    }

    /// Replaces an item's pending content.
    pub fn update(&self, id: &str, base_revision: u64, kind: ViewKind, item_kind: Kind, content: String) {
        let mut state = self.shared.state();
        if state.closing || state.completed.get(id).is_some_and(|&done| base_revision < done) {
            return;
        }
        if !state.pending.contains_key(id) {
            if state.order.len() >= MAX_PENDING {
                if let Some(oldest) = state.order.pop_front() {
                    state.pending.remove(&oldest);
                }
            }
            state.order.push_back(id.to_string());
        }
        state.pending.insert(id.to_string(), Pending { base_revision, kind, item_kind, content });
        drop(state);
        self.shared.wake.notify_one();
    }

    /// Drops an item's pending content before the caller publishes its durable event.
    pub fn complete(&self, id: &str, revision: u64) {
        let mut state = self.shared.state();
        if revision > 0 {
            if let Some(done) = state.completed.get_mut(id) {
                *done = revision.max(*done);
            } else {
                if state.completed_order.len() >= MAX_COMPLETED {
                    if let Some(oldest) = state.completed_order.pop_front() {
                        state.completed.remove(&oldest);
                    }
                }
                state.completed_order.push_back(id.to_string());
                state.completed.insert(id.to_string(), revision);
            }
        }
        if state.pending.remove(id).is_some() {
            state.order.retain(|key| key != id);
        }
    }

    /// Publishes what is pending, at the same pace, and waits for the publisher. A close that is
    /// given up on changes nothing: the next one waits again. A publisher that failed makes every
    /// close fail with its code.
    pub async fn close(&self) -> Result<(), Error> {
        self.shared.state().closing = true;
        self.shared.wake.notify_one();
        self.shared.ended.cancelled().await;
        match self.shared.state().failure {
            None => Ok(()),
            Some(code) => Err(Error::new(code, "transcript publisher failed")),
        }
    }
}

/// Dropping the coalescer without closing it stops the publisher and discards what is pending.
impl Drop for DeltaCoalescer {
    fn drop(&mut self) {
        self.task.stop();
    }
}

/// How much of the held text is compared to tell that `text` continues it: a stream that started
/// over under the same item is replaced, not appended to.
const TAIL: usize = 64;

fn continues(held: &str, text: &str) -> bool {
    let from = held.len().saturating_sub(TAIL);
    text.len() >= held.len() && text.is_char_boundary(held.len()) && held.as_bytes().get(from..) == text.as_bytes().get(from..held.len())
}

fn stopped() -> Error {
    Error::new(Code::Canceled, "transcript coalescer stopped")
}

async fn run(shared: Arc<Shared>, stop: CancellationToken, sink: Arc<dyn DeltaSink>, redactor: Arc<dyn Redactor>) -> Result<(), Error> {
    let mut last: Option<Instant> = None;
    loop {
        if stop.is_cancelled() {
            return Err(stopped());
        }
        let (pending, closing) = {
            let state = shared.state();
            (!state.order.is_empty(), state.closing)
        };
        if !pending {
            if closing {
                return Ok(());
            }
            tokio::select! {
                biased;
                () = stop.cancelled() => return Err(stopped()),
                () = shared.wake.notified() => continue,
            }
        }
        if let Some(last) = last {
            tokio::select! {
                biased;
                () = stop.cancelled() => return Err(stopped()),
                () = tokio::time::sleep_until(last + PACE) => {}
            }
        }
        let next = {
            let mut state = shared.state();
            state.order.pop_front().and_then(|id| state.pending.remove(&id).map(|pending| (id, pending)))
        };
        let Some((item_id, pending)) = next else { continue };
        let view = build_view(pending.kind, &pending.content, redactor.as_ref());
        sink.publish(Delta { item_id, base_revision: pending.base_revision, kind: pending.item_kind, view });
        last = Some(Instant::now());
    }
}
