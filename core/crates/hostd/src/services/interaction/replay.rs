//! One run of each answer: a retry with the same `command_id` attaches to the answer in flight or
//! gets its success. An answer runs detached from the call that started it, so a client that goes
//! away leaves nothing half done. Failures are forgotten, as the Go host does: the retry is judged
//! again.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::sync::watch;
use tokio::time::Instant;

/// The commands kept, in flight and answered.
const CAPACITY: usize = 1024;
/// How long a success answers its retries.
const RETENTION: Duration = Duration::from_secs(600);

type Outcome = Option<Result<(), (Code, String)>>;

struct Entry {
    /// What the command asked for: a retry asks for the same.
    meaning: [u8; 32],
    outcome: watch::Receiver<Outcome>,
    answered: Option<Instant>,
}

#[derive(Default)]
struct Held {
    entries: HashMap<[u8; 32], Entry>,
    order: VecDeque<[u8; 32]>,
    /// Raised by each clearing: a run that started before it settles nothing.
    epoch: u64,
}

impl Held {
    /// Drops successes past their retention, and the oldest one while the memory is full. One in
    /// flight is never dropped.
    fn evict(&mut self) {
        let mut full = self.entries.len() >= CAPACITY;
        let Self { entries, order, .. } = self;
        order.retain(|id| {
            let Some(entry) = entries.get(id) else { return false };
            let Some(answered) = entry.answered else { return true };
            if answered.elapsed() > RETENTION || full {
                entries.remove(id);
                full = entries.len() >= CAPACITY;
                return false;
            }
            true
        });
    }
}

pub(super) struct Replay {
    held: Arc<Mutex<Held>>,
    /// Random, for this process: a digest of a typed secret cannot be tried against guesses
    /// without it.
    salt: [u8; 32],
}

fn held(state: &Mutex<Held>) -> MutexGuard<'_, Held> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Settles the entry of `id` when its task ends, also by a panic: only a success stays.
struct Settling {
    state: Arc<Mutex<Held>>,
    id: [u8; 32],
    epoch: u64,
    done: bool,
}

impl Drop for Settling {
    fn drop(&mut self) {
        let mut state = held(&self.state);
        if state.epoch != self.epoch {
            return;
        }
        if self.done {
            if let Some(entry) = state.entries.get_mut(&self.id) {
                entry.answered = Some(Instant::now());
            }
        } else {
            state.entries.remove(&self.id);
            state.order.retain(|id| *id != self.id);
        }
    }
}

fn lost() -> Error {
    Error::new(Code::Internal, "the answer failed")
}

impl Replay {
    pub(super) fn new(salt: [u8; 32]) -> Self {
        Self { held: Arc::default(), salt }
    }

    /// What every digest of an answer starts with.
    pub(super) fn salt(&self) -> &[u8; 32] {
        &self.salt
    }

    /// Forgets every command: a retry is judged again.
    pub(super) fn clear(&self) {
        let mut state = held(&self.held);
        state.epoch += 1;
        state.entries.clear();
        state.order.clear();
    }

    /// Runs `work` once for the command `id`, or waits for the run that has it.
    pub(super) async fn run(
        &self,
        id: [u8; 32],
        meaning: [u8; 32],
        work: impl Future<Output = Result<(), Error>> + Send + 'static,
    ) -> Result<(), Error> {
        let mut outcome = self.attach(id, meaning, work)?;
        let done = outcome.wait_for(Option::is_some).await.map_err(|_| lost())?.clone();
        done.ok_or_else(lost)?.map_err(|(code, message)| Error::new(code, message))
    }

    fn attach(
        &self,
        id: [u8; 32],
        meaning: [u8; 32],
        work: impl Future<Output = Result<(), Error>> + Send + 'static,
    ) -> Result<watch::Receiver<Outcome>, Error> {
        let mut state = held(&self.held);
        state.evict();
        if let Some(entry) = state.entries.get(&id) {
            if entry.meaning != meaning {
                return Err(Error::new(Code::InvalidArgument, "command ID was previously used with different request ID or outcome"));
            }
            return Ok(entry.outcome.clone());
        }
        if state.entries.len() >= CAPACITY {
            return Err(Error::new(Code::Unavailable, "too many answers are in flight"));
        }
        let (done, outcome) = watch::channel(None);
        state.entries.insert(id, Entry { meaning, outcome: outcome.clone(), answered: None });
        state.order.push_back(id);
        let epoch = state.epoch;
        drop(state);
        let mut settling = Settling { state: Arc::clone(&self.held), id, epoch, done: false };
        tokio::spawn(async move {
            let result = work.await.map_err(|err| (err.code(), err.message().to_owned()));
            settling.done = result.is_ok();
            // Settled before the callers hear of it, so that a retry finds the right state.
            drop(settling);
            done.send_replace(Some(result));
        });
        Ok(outcome)
    }
}

#[cfg(test)]
#[path = "../../tests/interaction_replay.rs"]
mod tests;
