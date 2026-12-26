//! One run of each state-changing command: a retry with the same `command_id` attaches to the
//! operation in flight or gets its outcome. An operation runs detached from the call that started
//! it, so a caller that goes away does not stop it. The port of `vendor_ops.go`; this memory is
//! bounded and forgets, and what a restart must still know is in the store (see `deliver.rs`).

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use tokio::time::Instant;

use super::failure::{command_conflict, Failed};

/// The operations kept, in flight and finished.
const CAPACITY: usize = 1024;
/// How long a finished operation answers its retries.
const RETENTION: Duration = Duration::from_secs(600);
/// The longest one call waits for its operation. It covers the snapshot cap a send may sit
/// behind, and stays under the client's 30 second call timeout.
pub(super) const ANSWER_LIMIT: Duration = Duration::from_secs(25);

type Outcome<T> = Option<Result<T, Failed>>;

struct Entry<T> {
    digest: [u8; 32],
    outcome: watch::Receiver<Outcome<T>>,
    finished: Option<Instant>,
}

struct State<T> {
    entries: HashMap<[u8; 32], Entry<T>>,
    order: VecDeque<[u8; 32]>,
}

/// Marks the operation of `id` finished when its task ends, also by a panic: an entry in flight
/// is never dropped. One that reached nothing is forgotten instead, so that its id may be tried
/// again.
struct Finishing<T> {
    state: Arc<Mutex<State<T>>>,
    id: [u8; 32],
    unsent: bool,
}

impl<T> Drop for Finishing<T> {
    fn drop(&mut self) {
        let mut state = lock(&self.state);
        if self.unsent {
            state.entries.remove(&self.id);
            state.order.retain(|id| *id != self.id);
        } else if let Some(entry) = state.entries.get_mut(&self.id) {
            entry.finished = Some(Instant::now());
        }
    }
}

pub(super) struct Commands<T> {
    state: Arc<Mutex<State<T>>>,
}

pub(super) fn sha256(data: impl AsRef<[u8]>) -> [u8; 32] {
    Sha256::digest(data.as_ref()).into()
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The digest of a command's meaning: only it is kept, never the text. Each part carries its
/// length, so that no text reads as another split of the parts.
pub(super) fn digest(canonical: &[&str]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in canonical {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize().into()
}

fn lock<T>(state: &Mutex<State<T>>) -> MutexGuard<'_, State<T>> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T: Clone + Send + Sync + 'static> Commands<T> {
    pub(super) fn new() -> Self {
        Self { state: Arc::new(Mutex::new(State { entries: HashMap::new(), order: VecDeque::new() })) }
    }

    /// Starts or attaches to the operation of `command_id` and waits for it for at most `limit`
    /// and [`ANSWER_LIMIT`]. `Ok(None)` means it still runs.
    pub(super) async fn run(
        &self,
        command_id: &str,
        canonical: &[&str],
        limit: Duration,
        work: impl Future<Output = Result<T, Failed>> + Send + 'static,
    ) -> Result<Option<T>, Failed> {
        if command_id.is_empty() {
            return Err(Failed::new(Code::InvalidArgument, "command_id is required"));
        }
        let mut outcome = self.attach(sha256(command_id), digest(canonical), work)?;
        let waited = tokio::time::timeout(limit.min(ANSWER_LIMIT), outcome.wait_for(Option::is_some)).await;
        match waited {
            Err(_) => Ok(None),
            Ok(Ok(done)) => done.clone().transpose(),
            // The operation's task ended without an outcome: it panicked.
            Ok(Err(_)) => Err(Failed::new(Code::Internal, "the vendor session operation failed")),
        }
    }

    fn attach(
        &self,
        id: [u8; 32],
        digest: [u8; 32],
        work: impl Future<Output = Result<T, Failed>> + Send + 'static,
    ) -> Result<watch::Receiver<Outcome<T>>, Failed> {
        let mut state = lock(&self.state);
        evict(&mut state);
        if let Some(entry) = state.entries.get(&id) {
            if entry.digest != digest {
                return Err(command_conflict());
            }
            return Ok(entry.outcome.clone());
        }
        if state.entries.len() >= CAPACITY {
            return Err(Failed::new(Code::Unavailable, "too many vendor commands are in flight"));
        }
        let (done, outcome) = watch::channel(None);
        state.entries.insert(id, Entry { digest, outcome: outcome.clone(), finished: None });
        state.order.push_back(id);
        drop(state);
        let mut finishing = Finishing { state: Arc::clone(&self.state), id, unsent: false };
        tokio::spawn(async move {
            let result = work.await;
            finishing.unsent = result.as_ref().is_err_and(|failed| failed.unsent);
            drop(finishing);
            done.send_replace(Some(result));
        });
        Ok(outcome)
    }
}

/// Drops finished operations past retention, and the oldest finished ones while the memory is
/// full. One in flight is never dropped, so a retry finds it.
fn evict<T>(state: &mut State<T>) {
    let mut full = state.entries.len() >= CAPACITY;
    let State { entries, order } = state;
    order.retain(|id| {
        let Some(finished) = entries.get(id).and_then(|entry| entry.finished) else { return true };
        if finished.elapsed() > RETENTION || full {
            entries.remove(id);
            full = entries.len() >= CAPACITY;
            return false;
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn panics() -> Result<(), Failed> {
        panic!("an operation that panics")
    }

    #[tokio::test(start_paused = true)]
    async fn an_operation_that_panicked_is_forgotten_as_a_finished_one_is() {
        let commands: Commands<()> = Commands::new();
        let limit = Duration::from_secs(60);
        assert!(commands.run("c", &["x"], limit, panics()).await.is_err());
        tokio::time::advance(RETENTION + Duration::from_secs(1)).await;
        // The id then names a new operation, also one of another meaning.
        let again = commands.run("c", &["y"], limit, async { Ok(()) }).await;
        assert!(matches!(again, Ok(Some(()))));
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_is_answered_under_the_client_timeout_while_its_work_goes_on() {
        let commands: Commands<()> = Commands::new();
        let run = commands.run("c", &["x"], Duration::from_secs(60), std::future::pending());
        let answered = tokio::time::timeout(Duration::from_secs(29), run).await;
        assert!(matches!(answered, Ok(Ok(None))), "the client gives up after 30 seconds");
    }
}
