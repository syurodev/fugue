//! The snapshots around the turns of a session: one before a turn's input reaches the vendor, one
//! when the turn ends. The Rust port of the turn diff code of `internal/app`.

mod backoff;
mod baselines;
mod end;
mod item;
mod overlap;
mod scan;

use std::collections::{HashMap, HashSet};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use futures::future::join_all;
use tokio::sync::Semaphore;
use tokio::time::{timeout_at, Instant};

use baselines::candidates;
pub use baselines::{BaselineStatus, BaselineView, BASELINE_FILE_CAP};
pub use end::TurnEnd;
#[cfg(test)]
pub(crate) use item::turn_diff_item;
pub use item::MAX_DIFF_FILES;
pub use overlap::Overlaps;
#[cfg(test)]
pub(crate) mod internals {
    pub(crate) use super::baselines::{candidates, records, Baselines};
    pub(crate) use super::scan::{mask_value, Collector};
}
pub use scan::MAX_LISTED_FINDINGS;

use backoff::Backoff;
use baselines::Baselines;

use crate::error::{self, Result};
use crate::repo::{Captured, Context, Repo, Slot};
use crate::store::Store;

/// One directory a turn works in. `label` names it in the paths of the changes; a session with one
/// working directory leaves it empty.
#[derive(Debug, Clone)]
pub struct Root {
    pub label: String,
    pub path: PathBuf,
}

impl Root {
    /// The one working directory of a session.
    pub fn single(path: impl Into<PathBuf>) -> Self {
        Self { label: String::new(), path: path.into() }
    }
}

struct Started {
    label: String,
    repo: Arc<Repo>,
    start: Captured,
    /// The other directories of the call that are inside this one.
    below: Vec<Vec<u8>>,
}

/// The snapshot of one turn's start. Dropping it releases its refs, so nothing keeps the trees.
struct Pin {
    id: String,
    session: String,
    created: SystemTime,
    roots: Vec<Started>,
    /// The directories whose start could not be recorded.
    missing: usize,
    /// Every repository that may hold a ref of this id, also one whose capture was cut off.
    holders: Vec<Arc<Repo>>,
}

impl Drop for Pin {
    fn drop(&mut self) {
        for repo in &self.holders {
            repo.holds.fetch_sub(1, Ordering::AcqRel);
            // A ref left behind is swept by the next maintenance.
            let _ = repo.drop_checkpoint(&self.id);
        }
    }
}

/// The ids of the captures that are under way, so that maintenance leaves their refs.
#[derive(Default)]
struct Pending(Mutex<HashSet<String>>);

struct PendingId<'a>(&'a Pending, String);

impl Drop for PendingId<'_> {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.1);
    }
}

/// The turn snapshots of the host.
pub struct Turns {
    pub(crate) store: Store,
    ids: Arc<dyn IdGenerator>,
    pub(crate) clock: Arc<dyn Clock>,
    pins: Mutex<HashMap<String, Pin>>,
    pending: Pending,
    overlaps: Overlaps,
    baselines: Baselines,
    /// The directories worked on at once, over all calls.
    slots: Semaphore,
    backoff: Backoff,
}

impl Turns {
    pub fn new(store: Store, ids: Arc<dyn IdGenerator>, clock: Arc<dyn Clock>) -> Self {
        Self {
            slots: Semaphore::new(store.limits().concurrency.max(1)),
            backoff: Backoff::default(),
            store,
            ids,
            clock,
            pins: Mutex::default(),
            pending: Pending::default(),
            overlaps: Overlaps::default(),
            baselines: Baselines::default(),
        }
    }

    fn pins(&self) -> std::sync::MutexGuard<'_, HashMap<String, Pin>> {
        self.pins.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn new_id(&self) -> Result<(String, PendingId<'_>)> {
        let id = self.ids.new_id().map_err(|err| Error::wrap(Code::Internal, "snapshot: generate an id", err))?;
        Ok((id.clone(), self.under_way(&id)))
    }

    /// Keeps the refs of `id` from maintenance while the guard lives.
    fn under_way(&self, id: &str) -> PendingId<'_> {
        self.pending.0.lock().unwrap_or_else(PoisonError::into_inner).insert(id.to_owned());
        PendingId(&self.pending, id.to_owned())
    }

    /// Records every directory, several at once, into `pin`. Each gets until `deadline`; what
    /// fails is counted missing and the first failure returned.
    async fn capture_all(&self, context: &Context, roots: &[Root], pin: &mut Pin, deadline: Option<Instant>) -> Option<Error> {
        let mut jobs = Vec::with_capacity(roots.len());
        let mut failure = None;
        for root in roots {
            match self.store.repo(&root.path) {
                Ok(repo) => {
                    repo.holds.fetch_add(1, Ordering::AcqRel);
                    pin.holders.push(Arc::clone(&repo));
                    jobs.push((root.label.clone(), repo));
                }
                Err(err) => {
                    pin.missing += 1;
                    failure.get_or_insert(err);
                }
            }
        }
        let id = pin.id.as_str();
        let inside: Vec<Vec<Vec<u8>>> = jobs.iter().map(|(_, repo)| below(&repo.work_tree, &jobs)).collect();
        // All are under way at once and the permits set the pace, so one slow directory does not
        // hold back what is queued behind a finished one.
        let captures: Vec<_> = jobs
            .into_iter()
            .zip(inside)
            .map(|((label, repo), below)| async move {
                let captured = self.capture_one(context, &repo, id, Slot::Before, &below, deadline).await;
                (label, repo, below, captured)
            })
            .collect();
        for (label, repo, below, captured) in join_all(captures).await {
            match captured {
                Ok(start) => pin.roots.push(Started { label, repo, start, below }),
                Err(err) => {
                    pin.missing += 1;
                    failure.get_or_insert(err);
                }
            }
        }
        failure
    }

    /// One snapshot, in its turn and by `deadline`. A directory that used a whole cap is left
    /// alone for a while, so that it does not cost every turn that long.
    async fn capture_one(
        &self,
        context: &Context,
        repo: &Arc<Repo>,
        id: &str,
        slot: Slot,
        below: &[Vec<u8>],
        deadline: Option<Instant>,
    ) -> Result<Captured> {
        if deadline.is_some() && self.backoff.holds(&repo.work_tree, self.clock.now()) {
            return Err(error::unavailable("the directory was too slow a moment ago"));
        }
        let mut started = None;
        let work = async {
            let _slot = self.slots.acquire().await.map_err(|_| error::internal("the snapshots are closed"))?;
            started = Some(Instant::now());
            repo.capture(context, id, slot, below).await
        };
        let captured = match deadline {
            Some(deadline) => timeout_at(deadline, work).await.unwrap_or_else(|_| Err(error::timed_out("the turn snapshot"))),
            None => work.await,
        };
        let cap: Duration = self.store.limits().turn_cap;
        match &captured {
            Ok(_) => self.backoff.clear(&repo.work_tree),
            Err(err) if err.code() == Code::DeadlineExceeded && started.is_some_and(|at| at.elapsed() >= cap / 2) => {
                self.backoff.strike(&repo.work_tree, self.clock.now());
            }
            Err(_) => {}
        }
        captured
    }

    fn pin(&self, id: String, session: &str) -> Pin {
        Pin { id, session: session.to_owned(), created: self.clock.now(), roots: Vec::new(), missing: 0, holders: Vec::new() }
    }

    /// Primes the shadow indexes of `roots`, so the first turn's start is incremental.
    pub async fn warm(&self, roots: &[Root]) -> Result<()> {
        let context = self.store.context().await?;
        let (id, _pending) = self.new_id()?;
        let mut pin = self.pin(id, "");
        self.capture_all(&context, roots, &mut pin, None).await.map_or(Ok(()), Err)
    }

    /// The snapshot before a turn's input is sent, within the turn cap. A directory that cannot be
    /// recorded in time is left out and the turn's item says partial; with none recorded this
    /// fails, and the turn goes on without a diff.
    pub async fn begin(&self, session: &str, roots: &[Root]) -> Result<String> {
        if session.is_empty() || roots.is_empty() {
            return Err(error::invalid("a turn snapshot needs a session and a directory"));
        }
        let deadline = Instant::now() + self.store.limits().turn_cap;
        let context = timeout_at(deadline, self.store.context()).await.map_err(|_| error::timed_out("the turn snapshot"))??;
        let (id, _pending) = self.new_id()?;
        let mut pin = self.pin(id.clone(), session);
        let failure = self.capture_all(&context, roots, &mut pin, Some(deadline)).await;
        if pin.roots.is_empty() {
            return Err(failure.unwrap_or_else(|| error::unavailable("no directory was recorded")));
        }
        let evicted = {
            let mut pins = self.pins();
            pins.insert(id.clone(), pin);
            evict(&mut pins, session, self.store.limits().max_turns_per_session)
        };
        drop(evicted);
        Ok(id)
    }

    /// Releases the snapshot of a turn that never started.
    pub fn discard(&self, id: &str) {
        let pin = self.pins().remove(id);
        drop(pin);
    }

    /// Marks a turn as open on its directories, for the overlap of sessions.
    pub fn track<P: AsRef<Path>>(&self, session: &str, turn: &str, dirs: &[P]) {
        self.overlaps.begin(dirs, session, turn);
    }

    /// Forgets all a session still holds.
    pub fn release_session(&self, session: &str) {
        let released: Vec<Pin> = {
            let mut pins = self.pins();
            let ids: Vec<String> = pins.values().filter(|pin| pin.session == session).map(|pin| pin.id.clone()).collect();
            ids.iter().filter_map(|id| pins.remove(id)).collect()
        };
        drop(released);
        self.overlaps.end_session(session);
        self.baselines.drop_session(session);
    }

    /// The content the file at `path` (canonical, absolute) had when the turn of this session that
    /// last changed it started, or why there is none.
    pub fn baseline(&self, session: &str, path: &Path) -> BaselineView {
        self.baselines.view(session, path)
    }

    #[cfg(test)]
    pub(crate) fn slots(&self) -> &Semaphore {
        &self.slots
    }

    /// The turn snapshots held now.
    pub fn held(&self) -> usize {
        self.pins().len()
    }

    pub fn overlaps(&self) -> &Overlaps {
        &self.overlaps
    }

    /// Drops the snapshots past the retention and returns how many.
    pub(crate) fn expire(&self) -> usize {
        let (now, keep) = (self.clock.now(), self.store.limits().retention);
        let expired: Vec<Pin> = {
            let mut pins = self.pins();
            let old = |pin: &&Pin| now.duration_since(pin.created).is_ok_and(|age| age > keep);
            let ids: Vec<String> = pins.values().filter(old).map(|pin| pin.id.clone()).collect();
            ids.iter().filter_map(|id| pins.remove(id)).collect()
        };
        expired.len()
    }

    /// The checkpoint ids whose refs must stay.
    pub(crate) fn live_ids(&self) -> HashSet<String> {
        // Under the lock of the pins, so no id is between the two sets while they are read.
        let pins = self.pins();
        let mut ids: HashSet<String> = self.pending.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
        ids.extend(pins.keys().cloned());
        ids
    }
}

/// The directories of `all` that are inside `dir`, relative to it.
fn below(dir: &Path, all: &[(String, Arc<Repo>)]) -> Vec<Vec<u8>> {
    let inside = all.iter().filter_map(|(_, repo)| repo.work_tree.strip_prefix(dir).ok());
    inside.map(|rel| rel.as_os_str().as_bytes().to_vec()).filter(|rel| !rel.is_empty()).collect()
}

/// Takes out the oldest snapshots of a session over its quota.
fn evict(pins: &mut HashMap<String, Pin>, session: &str, quota: usize) -> Vec<Pin> {
    let mut held: Vec<(SystemTime, String)> =
        pins.values().filter(|pin| pin.session == session).map(|pin| (pin.created, pin.id.clone())).collect();
    held.sort_by(|a, b| b.cmp(a));
    held.iter().skip(quota.max(1)).filter_map(|(_, id)| pins.remove(id)).collect()
}
