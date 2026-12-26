//! The previews that wait for their apply: at most eight and at most 128 MiB together, for thirty
//! minutes, each applied by one call at a time. An apply names its preview, so what is written is
//! what was shown.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;

use crate::error::{coded, import_invalid, Failure};
use crate::import::{ApplyInput, ApplyResult, Preview};
use crate::store::{require, Memory};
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

/// The previews of one host, the oldest first.
#[derive(Clone)]
pub struct Previews {
    kept: Arc<Mutex<Vec<Kept>>>,
    most_bytes: usize,
}

impl Default for Previews {
    fn default() -> Self {
        Self::holding(PREVIEW_BYTES)
    }
}

/// A preview that is being applied. Dropped, it waits for another try unless it was used up.
struct Claim {
    previews: Previews,
    id: String,
    used: bool,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut kept = self.previews.lock();
        if self.used {
            kept.retain(|kept| kept.id != self.id);
        } else if let Some(kept) = kept.iter_mut().find(|kept| kept.id == self.id) {
            kept.applying = false;
        }
    }
}

fn stale() -> Failure {
    coded(Code::MemoryImportStale, "import preview not found or expired")
}

impl Previews {
    /// Previews that hold at most `most_bytes` together.
    pub fn holding(most_bytes: usize) -> Self {
        Self { kept: Arc::default(), most_bytes }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Kept>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn expire(kept: &mut Vec<Kept>, now: Time) {
        let ttl = PREVIEW_TTL.as_secs() as i64;
        kept.retain(|kept| kept.applying || now < Time { secs: kept.made.secs + ttl, ..kept.made });
    }

    /// What the kept previews hold, as [`Preview::bytes`] counts it.
    pub fn bytes(&self) -> usize {
        self.lock().iter().map(|kept| kept.bytes).sum()
    }

    /// Keeps `preview` under `id`. The oldest idle ones go while eight are kept or there is no
    /// room for its bytes; one that is being applied stays.
    pub fn keep(&self, id: String, workspace_id: String, preview: Arc<Preview>, now: Time) -> Result<(), Failure> {
        let bytes = preview.bytes();
        if bytes > self.most_bytes {
            return Err(import_invalid("memory import preview is too large"));
        }
        let mut kept = self.lock();
        Self::expire(&mut kept, now);
        while kept.len() >= PREVIEW_CAP || kept.iter().map(|kept| kept.bytes).sum::<usize>() > self.most_bytes - bytes {
            let idle = kept.iter().position(|kept| !kept.applying);
            let idle = idle.ok_or_else(|| coded(Code::Unavailable, "too many memory imports are being applied"))?;
            kept.remove(idle);
        }
        kept.push(Kept { id, workspace_id, made: now, applying: false, bytes, preview });
        Ok(())
    }

    fn claim(&self, id: &str, workspace_id: &str, now: Time) -> Result<(Claim, Arc<Preview>), Failure> {
        let mut kept = self.lock();
        Self::expire(&mut kept, now);
        let found = kept.iter_mut().find(|kept| kept.id == id && kept.workspace_id == workspace_id && !kept.applying);
        let found = found.ok_or_else(stale)?;
        found.applying = true;
        let preview = Arc::clone(&found.preview);
        Ok((Claim { previews: self.clone(), id: id.to_owned(), used: false }, preview))
    }

    /// Applies the preview `id`. It is used up by a success or by a changed workspace; after any
    /// other refusal the person may try again. The work runs on even when the caller goes away, so
    /// no preview stays claimed and no apply stops half way.
    pub async fn apply(&self, memory: &Memory, id: &str, input: ApplyInput) -> Result<ApplyResult, Failure> {
        require(&[&input.workspace_id, id], "workspace_id and preview_id are required")?;
        let (mut claim, preview) = self.claim(id, &input.workspace_id, memory.now())?;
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
