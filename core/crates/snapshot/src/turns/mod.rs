//! The snapshots around the turns of a session: one before a turn's input reaches the vendor, one
//! when the turn ends. The Rust port of the turn diff code of `internal/app`.

mod backoff;
mod baselines;
mod capture;
mod end;
mod item;
mod left;
mod overlap;
mod scan;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use tokio::sync::Semaphore;
use tokio::time::{timeout_at, Instant};

use baselines::candidates;
pub(crate) use baselines::Baselines;
pub use baselines::{BaselineStatus, BaselineView, BASELINE_FILE_CAP};
use capture::{How, WARM_CAPS};
pub use end::TurnEnd;
#[cfg(test)]
pub(crate) use item::turn_diff_item;
pub use item::MAX_DIFF_FILES;
pub use left::Uncovered;
pub use overlap::Overlaps;
#[cfg(test)]
pub(crate) mod internals {
    pub(crate) use super::baselines::{candidates, records};
    pub(crate) use super::left::honest;
    pub(crate) use super::scan::{mask_value, Collector};
}
pub use scan::MAX_LISTED_FINDINGS;

use backoff::Backoff;

use crate::error::{self, Result};
use crate::repo::{Captured, Context, Repo};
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
    /// The time before the start snapshot was made.
    taken: SystemTime,
    /// The other directories of the call that are inside this one.
    below: Vec<Vec<u8>>,
}

/// A directory of a call that was not recorded, and why. The reason names no path and no content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub label: String,
    pub reason: String,
}

/// The snapshot of one turn's start. Dropping it releases its refs, so nothing keeps the trees.
struct Pin {
    id: String,
    session: String,
    created: SystemTime,
    roots: Vec<Started>,
    /// The directories whose start could not be recorded.
    missing: Vec<LeftOut>,
    /// Their paths, for the baselines below them. Never logged.
    lost: Vec<PathBuf>,
    /// Every repository that may hold a ref of this id, also one whose capture was cut off.
    holders: Vec<Arc<Repo>>,
    started: u64,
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
    baselines: Arc<Baselines>,
    /// How many turn starts were taken: the order of the baselines.
    starts: AtomicU64,
    /// The directories worked on at once, over all calls.
    slots: Semaphore,
    /// Of those, the ones the priming of directories may have together: it never takes them all,
    /// so that the start and the end of a turn do not wait behind it.
    warming: Semaphore,
    backoff: Backoff,
}

impl Turns {
    pub fn new(store: Store, ids: Arc<dyn IdGenerator>, clock: Arc<dyn Clock>) -> Self {
        let slots = store.limits().concurrency.max(1);
        Self {
            slots: Semaphore::new(slots),
            // A quarter of the places, and at least one of two or more, stays for the turns.
            warming: Semaphore::new((slots - (slots / 4).max(1)).max(1)),
            backoff: Backoff::default(),
            store,
            ids,
            clock,
            pins: Mutex::default(),
            pending: Pending::default(),
            overlaps: Overlaps::default(),
            baselines: Arc::default(),
            starts: AtomicU64::new(0),
        }
    }

    /// Asks the git commands under way to end and lets none start after, for a host that ends
    /// without a close. It neither waits nor needs the runtime.
    pub fn end_commands(&self) {
        self.store.groups.end();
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

    fn pin(&self, id: String, session: &str) -> Pin {
        Pin {
            id,
            session: session.to_owned(),
            created: self.clock.now(),
            roots: Vec::new(),
            missing: Vec::new(),
            lost: Vec::new(),
            holders: Vec::new(),
            started: 0,
        }
    }

    /// What the commands of one call on `roots` are given.
    async fn context(&self, roots: &[&Path]) -> Result<Context> {
        let mut context = self.store.context(roots).await?;
        context.baselines = Arc::clone(&self.baselines);
        context.check_within = Some(self.store.limits().turn_cap / 4);
        Ok(context)
    }

    /// Primes the shadow indexes of `roots`, so the first turn's start is incremental.
    pub async fn warm(&self, roots: &[Root]) -> Result<()> {
        // Far longer than a turn's cap, as priming is what takes a large directory long.
        let deadline = Instant::now() + self.store.limits().turn_cap.saturating_mul(WARM_CAPS);
        let paths: Vec<&Path> = roots.iter().map(|root| root.path.as_path()).collect();
        let mut context = timeout_at(deadline, self.context(&paths)).await.map_err(|_| error::timed_out("the priming"))??;
        context.check_within = None;
        let (id, _pending) = self.new_id()?;
        let mut pin = self.pin(id, "");
        let failure = self.capture_all(&context, roots, &mut pin, How::Warm(deadline)).await;
        let holders = pin.holders.clone();
        drop(pin);
        self.prune(&context, &holders, deadline).await;
        failure.map_or(Ok(()), Err)
    }

    /// The snapshot before a turn's input is sent, within the turn cap. A directory that cannot be
    /// recorded in time is left out and the turn's item says partial; with none recorded this
    /// fails, and the turn goes on without a diff.
    pub async fn begin(&self, session: &str, roots: &[Root]) -> Result<String> {
        self.begin_within(session, roots, self.store.limits().turn_cap).await
    }

    /// [`Turns::begin`] for a caller that spent part of the turn cap before, as on the search for
    /// the repositories: `left` is what remains of it.
    pub async fn begin_within(&self, session: &str, roots: &[Root], left: Duration) -> Result<String> {
        if session.is_empty() || roots.is_empty() {
            return Err(error::invalid("a turn snapshot needs a session and a directory"));
        }
        let deadline = Instant::now() + left.min(self.store.limits().turn_cap);
        let paths: Vec<&Path> = roots.iter().map(|root| root.path.as_path()).collect();
        let context = timeout_at(deadline, self.context(&paths)).await.map_err(|_| error::timed_out("the turn snapshot"))??;
        let (id, _pending) = self.new_id()?;
        let mut pin = self.pin(id.clone(), session);
        pin.started = self.starts.fetch_add(1, Ordering::Relaxed);
        let failure = self.capture_all(&context, roots, &mut pin, How::Turn(deadline)).await;
        if pin.roots.is_empty() {
            // The turn goes on and may write anywhere in them.
            let lost: Vec<PathBuf> = roots.iter().map(|root| root.path.clone()).collect();
            self.baselines.stale(session, pin.started, &[], &lost);
            return Err(failure.unwrap_or_else(|| error::unavailable("no directory was recorded")));
        }
        // What a rule came to cover since the last turn is pruned before this one goes on.
        self.prune(&context, &pin.holders, deadline).await;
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

    /// Marks a turn as open on its directories, canonical paths, for the overlap of sessions.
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

    /// The sessions that keep a baseline of the file at `path` (canonical, absolute), the
    /// latest-started turn first.
    pub fn baseline_holders(&self, path: &Path) -> Vec<String> {
        self.baselines.holders(path)
    }

    #[cfg(test)]
    pub(crate) fn slots(&self) -> &Semaphore {
        &self.slots
    }

    /// The directories the start of the held turn `id` could not record, for the host to log.
    pub fn left_out(&self, id: &str) -> Vec<LeftOut> {
        self.pins().get(id).map(|pin| pin.missing.clone()).unwrap_or_default()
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

/// Takes out the oldest snapshots of a session over its quota.
fn evict(pins: &mut HashMap<String, Pin>, session: &str, quota: usize) -> Vec<Pin> {
    let mut held: Vec<(SystemTime, String)> =
        pins.values().filter(|pin| pin.session == session).map(|pin| (pin.created, pin.id.clone())).collect();
    held.sort_by(|a, b| b.cmp(a));
    held.iter().skip(quota.max(1)).filter_map(|(_, id)| pins.remove(id)).collect()
}
