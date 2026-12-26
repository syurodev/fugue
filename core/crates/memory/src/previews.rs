//! The previews of imports: one is built at a time, and those that wait for their apply are at
//! most eight and at most 128 MiB together, for thirty minutes, each applied by one call at a
//! time. An apply names its preview, so what is written is what was shown.
//!
//! An expired preview is freed by a timer that exists only while one waits, so an idle host is
//! not woken. Calls of [`Previews`] that keep or apply belong on the async runtime.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::Code;
use tokio::runtime::Handle;
use tokio::sync::Semaphore;
use tokio::task::AbortHandle;

use crate::error::{coded, import_invalid, Failure};
use crate::import::{ApplyInput, ApplyResult, Preview};
use crate::store::{blocking, require, Memory};
use crate::time::Time;

/// How many previews are kept.
pub const PREVIEW_CAP: usize = 8;
/// How long one is kept.
pub const PREVIEW_TTL: Duration = Duration::from_secs(30 * 60);
/// What the kept previews may hold together, and so one of them.
pub const PREVIEW_BYTES: usize = 128 * 1024 * 1024;

struct Kept {
    id: String,
    workspace_id: String,
    made: Time,
    applying: bool,
    bytes: usize,
    preview: Arc<Preview>,
}

#[derive(Default)]
struct State {
    /// The oldest first.
    kept: Vec<Kept>,
    /// Wakes when the next idle preview expires.
    timer: Option<AbortHandle>,
}

/// The previews of one host. A clone is the same previews.
#[derive(Clone)]
pub struct Previews {
    state: Arc<Mutex<State>>,
    clock: Arc<dyn Clock>,
    most_bytes: usize,
    /// The place of the one preview being built.
    building: Arc<Semaphore>,
}

/// A preview that is being applied. Dropped, it waits for another try unless it was used up.
struct Claim {
    previews: Previews,
    id: String,
    used: bool,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut state = self.previews.lock();
        if self.used {
            state.kept.retain(|kept| kept.id != self.id);
        } else if let Some(kept) = state.kept.iter_mut().find(|kept| kept.id == self.id) {
            kept.applying = false;
        }
        self.previews.tidy(&mut state);
    }
}

fn stale() -> Failure {
    coded(Code::MemoryImportStale, "import preview not found or expired")
}

fn expiry(made: Time) -> Time {
    Time { secs: made.secs.saturating_add(PREVIEW_TTL.as_secs() as i64), ..made }
}

impl Previews {
    /// No previews, timed by `clock`.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self::holding(clock, PREVIEW_BYTES)
    }

    /// Previews that hold at most `most_bytes` together.
    pub fn holding(clock: Arc<dyn Clock>, most_bytes: usize) -> Self {
        Self { state: Arc::default(), clock, most_bytes, building: Arc::new(Semaphore::new(1)) }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> Time {
        Time::from_system(self.clock.now())
    }

    /// Drops the expired previews and sets the one timer to the expiry of the next idle one. With
    /// none idle there is no timer: the claim that gives a preview back comes here again.
    fn tidy(&self, state: &mut State) {
        let now = self.now();
        state.kept.retain(|kept| kept.applying || now < expiry(kept.made));
        if let Some(timer) = state.timer.take() {
            timer.abort();
        }
        let next = state.kept.iter().filter(|kept| !kept.applying).map(|kept| expiry(kept.made)).min();
        // Without a runtime the host is stopping, and its memory goes with it.
        let (Some(next), Ok(runtime)) = (next, Handle::try_current()) else {
            return;
        };
        let wait = Duration::from_millis(next.millis().saturating_sub(now.millis()).max(1).unsigned_abs());
        let previews = self.clone();
        let timer = runtime.spawn(async move {
            tokio::time::sleep(wait).await;
            previews.tidy(&mut previews.lock());
        });
        state.timer = Some(timer.abort_handle());
    }

    /// What the kept previews hold, as [`Preview::bytes`] counts it.
    pub fn bytes(&self) -> usize {
        self.lock().kept.iter().map(|kept| kept.bytes).sum()
    }

    #[cfg(test)]
    pub(crate) fn waits_for_an_expiry(&self) -> bool {
        self.lock().timer.as_ref().is_some_and(|timer| !timer.is_finished())
    }

    /// Reads `content` against the workspace, keeps the preview under `id` and answers with what
    /// `answer` makes of it, on a blocking thread. One preview is built at a time, since a build
    /// holds its file and all that is read of it, which the bound on the kept ones does not cover;
    /// another is `memory.rate_limited` meanwhile. The work runs on when the caller goes away, so
    /// the next build cannot start beside it.
    pub async fn preview<T: Send + 'static>(
        &self,
        memory: &Memory,
        id: String,
        workspace_id: String,
        content: Vec<u8>,
        answer: impl FnOnce(&Preview) -> T + Send + 'static,
    ) -> Result<T, Failure> {
        let place = Arc::clone(&self.building).try_acquire_owned();
        let place = place.map_err(|_| coded(Code::MemoryRateLimited, "another memory import is being read; try again"))?;
        let (previews, memory) = (self.clone(), memory.clone());
        let task = tokio::spawn(async move {
            let _place = place;
            let preview = Arc::new(memory.preview(&workspace_id, content).await?);
            let shown = Arc::clone(&preview);
            let answered = blocking(move || answer(&shown)).await?;
            previews.keep(id, workspace_id, preview)?;
            Ok(answered)
        });
        task.await.map_err(|_| coded(Code::Internal, "workspace memory import task"))?
    }

    /// Keeps `preview` under `id`. The oldest idle ones go while eight are kept or there is no
    /// room for its bytes; one that is being applied stays.
    pub(crate) fn keep(&self, id: String, workspace_id: String, preview: Arc<Preview>) -> Result<(), Failure> {
        let bytes = preview.bytes();
        if bytes > self.most_bytes {
            return Err(import_invalid("memory import preview is too large"));
        }
        let mut state = self.lock();
        self.tidy(&mut state);
        let kept = &mut state.kept;
        while kept.len() >= PREVIEW_CAP || kept.iter().map(|kept| kept.bytes).sum::<usize>() > self.most_bytes - bytes {
            let idle = kept.iter().position(|kept| !kept.applying);
            let idle = idle.ok_or_else(|| coded(Code::Unavailable, "too many memory imports are being applied"))?;
            kept.remove(idle);
        }
        kept.push(Kept { id, workspace_id, made: self.now(), applying: false, bytes, preview });
        self.tidy(&mut state);
        Ok(())
    }

    fn claim(&self, id: &str, workspace_id: &str) -> Result<(Claim, Arc<Preview>), Failure> {
        let mut state = self.lock();
        self.tidy(&mut state);
        let found = state.kept.iter_mut().find(|kept| kept.id == id && kept.workspace_id == workspace_id && !kept.applying);
        let found = found.ok_or_else(stale)?;
        found.applying = true;
        let preview = Arc::clone(&found.preview);
        self.tidy(&mut state);
        Ok((Claim { previews: self.clone(), id: id.to_owned(), used: false }, preview))
    }

    /// Applies the preview `id`. It is used up by a success or by a changed workspace; after any
    /// other refusal the person may try again. The work runs on even when the caller goes away, so
    /// no preview stays claimed and no apply stops half way.
    pub async fn apply(&self, memory: &Memory, id: &str, input: ApplyInput) -> Result<ApplyResult, Failure> {
        require(&[&input.workspace_id, id], "workspace_id and preview_id are required")?;
        let (mut claim, preview) = self.claim(id, &input.workspace_id)?;
        let memory = memory.clone();
        let task = tokio::spawn(async move {
            let applied = memory.apply(preview, input).await;
            claim.used = match &applied {
                Ok(_) => true,
                Err(failure) => failure.code() == Code::MemoryImportStale,
            };
            drop(claim);
            applied
        });
        task.await.map_err(|_| coded(Code::Internal, "workspace memory import task"))?
    }
}
