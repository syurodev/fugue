//! The pull requests of the items a client asked about, held in memory: the port of
//! `workitems_pr.go`. Nothing is read on a timer: only `RefreshWorkItems` starts `gh`, one at a
//! time, on one task.
//!
//! - An item read less than [`TTL`] ago, or waiting to be read, is skipped.
//! - A repository listed less than [`TTL`] ago is not listed again, one that failed not for
//!   [`FAILED_TTL`], the sign-in is asked for once every [`AUTH_TTL`], and a linked branch once
//!   every [`BRANCH_TTL`].
//! - One refresh starts no more `gh` once it has run for its budget.
//! - The journal hears of an item only when what a client is shown of it changed.
//! - [`Refresher::close`] drops what waits and gives the running `gh` its deadline.
//!
//! Callers: `rpc` and `mod`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::Code;
use fugue_workitems::{KeyMatch, WorkItem};
use fugue_workspace::Root;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

mod item;
mod listing;

use super::gh::{Failed, Gh, ALWAYS};
use super::link_rules::{Facts, Linker};
use super::pr::{PullRequest, Reader};
use super::sign_in::SignIn;
use crate::config::LogLevel;

pub(super) const TTL: Duration = Duration::from_secs(60);
pub(super) const AUTH_TTL: Duration = Duration::from_secs(5 * 60);
pub(super) const BRANCH_TTL: Duration = Duration::from_secs(10 * 60);
/// How long a repository that could not be listed is left alone.
pub(super) const FAILED_TTL: Duration = Duration::from_secs(30);
/// How long a request with a key that nothing can be made for is taken as seen.
pub(super) const NOWHERE_TTL: Duration = Duration::from_secs(10 * 60);
/// `workItemPRRefreshMaxItems`.
pub(super) const MAX_REQUESTED: usize = 200;
const QUEUED_BATCHES: usize = 64;
const MAX_ID_BYTES: usize = 256;
/// The most `gh pr list --head` runs of one refresh.
const BRANCH_QUERIES: usize = 32;
/// The most Jira items the titles of one refresh make.
const CREATED_PER_BATCH: usize = 32;

#[derive(Clone, Default)]
struct Kept {
    at: Option<SystemTime>,
    reader: Reader,
    prs: Vec<PullRequest>,
    /// By the path of the root, kept for a root that cannot be read next time.
    by_root: HashMap<String, Vec<PullRequest>>,
}

/// A request that needs no more work now.
#[derive(Clone)]
struct Seen {
    /// The keys it named and the sites they were read for: other ones are work again.
    keys: Vec<KeyMatch>,
    sites: Vec<String>,
    /// When a key of it had nowhere to go; `None` once all are linked.
    nowhere: Option<SystemTime>,
}

#[derive(Default)]
struct Listing {
    at: Option<SystemTime>,
    prs: Arc<Vec<PullRequest>>,
    elsewhere: bool,
    failed_at: Option<SystemTime>,
    /// By workspace, repository and number.
    seen: BTreeMap<(String, String, i32), Seen>,
}

/// What one `gh pr list --head` gave, and when.
type BranchRead = (SystemTime, Arc<Vec<PullRequest>>);

#[derive(Default)]
struct Cache {
    reader: Reader,
    busy: HashSet<String>,
    items: HashMap<String, Kept>,
    roots: HashMap<String, Listing>,
    branches: HashMap<(String, String), BranchRead>,
    /// By item: the requests dismissed while it waits or is read.
    dismissed: HashMap<String, HashSet<String>>,
    /// Items whose change the journal has not been told of: one it could not take, or one a change
    /// of who is signed in hides or shows.
    untold: HashSet<String>,
    /// The ones of the last change of who is signed in, told of once the batch has read its own.
    flipped: Vec<String>,
}

/// What one root gave.
enum Listed {
    Prs(Arc<Vec<PullRequest>>),
    /// No repository of GitHub.
    Elsewhere,
    Failed,
}

struct Wanted {
    item: WorkItem,
    facts: Arc<Facts>,
    roots: Vec<Root>,
}

/// What one refresh may still do.
struct Spent {
    branches: usize,
    created: usize,
    /// No `gh` is started after it.
    until: Instant,
}

impl Spent {
    fn out_of_time(&self) -> bool {
        Instant::now() >= self.until
    }
}

/// What `RefreshWorkItems` answers.
pub(super) struct Scheduled {
    pub(super) scheduled: Vec<String>,
    pub(super) skipped_fresh: Vec<String>,
    pub(super) reader: Reader,
}

struct Shared {
    linker: Arc<Linker>,
    gh: Arc<Gh>,
    signins: Arc<SignIn>,
    budget: Duration,
    clock: Arc<dyn Clock>,
    cache: Mutex<Cache>,
}

pub(super) struct Refresher {
    shared: Arc<Shared>,
    queue: Mutex<Option<mpsc::Sender<Vec<String>>>>,
    stop: CancellationToken,
    worker: Mutex<Option<JoinHandle<()>>>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The ids to read, each once: `deduplicateItemIDs`.
fn requested(ids: Vec<String>) -> Result<Vec<String>, &'static str> {
    if ids.len() > MAX_REQUESTED {
        return Err("at most 200 item_ids may be refreshed at once");
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        let id = id.trim();
        if id.is_empty() {
            return Err("item_id must not be empty");
        }
        if id.len() > MAX_ID_BYTES {
            return Err("item_id is too long");
        }
        if seen.insert(id.to_owned()) {
            out.push(id.to_owned());
        }
    }
    Ok(out)
}

impl Refresher {
    /// Starts the task that reads. `clock` says how old what is held is, `budget` how long one
    /// refresh goes on starting `gh`.
    pub(super) fn start(linker: Arc<Linker>, gh: Arc<Gh>, signins: Arc<SignIn>, clock: Arc<dyn Clock>, budget: Duration) -> Self {
        let shared = Arc::new(Shared { linker, gh, signins, budget, clock, cache: Mutex::default() });
        let (queue, mut batches) = mpsc::channel::<Vec<String>>(QUEUED_BATCHES);
        let stop = CancellationToken::new();
        let (reading, stopped) = (Arc::clone(&shared), stop.clone());
        let worker = tokio::spawn(async move {
            let work = async {
                while let Some(batch) = batches.recv().await {
                    reading.batch(&batch).await;
                    let mut cache = held(&reading.cache);
                    batch.iter().for_each(|id| {
                        cache.busy.remove(id);
                        cache.dismissed.remove(id);
                    });
                }
            };
            // The running `gh` goes on: the close waits for it.
            tokio::select! {
                () = stopped.cancelled() => {}
                () = work => {}
            }
        });
        Self { shared, queue: Mutex::new(Some(queue)), stop, worker: Mutex::new(Some(worker)) }
    }

    pub(super) fn reader(&self) -> Reader {
        if !self.shared.gh.found() {
            return Reader::GhMissing;
        }
        held(&self.shared.cache).reader
    }

    /// The requests of one item as last read; none while `gh` cannot be used.
    pub(super) fn of(&self, item_id: &str) -> Vec<PullRequest> {
        if self.reader() != Reader::Ok {
            return Vec::new();
        }
        held(&self.shared.cache).items.get(item_id).map(|kept| kept.prs.clone()).unwrap_or_default()
    }

    /// Takes a request the user dismissed from an item out of what is held of it.
    pub(super) fn forget(&self, item_id: &str, reference: &str) {
        let mut cache = held(&self.shared.cache);
        // The refresh of it may have read its links before this.
        if cache.busy.contains(item_id) {
            cache.dismissed.entry(item_id.to_owned()).or_default().insert(reference.to_owned());
        }
        if let Some(kept) = cache.items.get_mut(item_id) {
            kept.prs.retain(|pr| pr.reference() != reference);
            kept.by_root.values_mut().for_each(|prs| prs.retain(|pr| pr.reference() != reference));
        }
    }

    pub(super) fn schedule(&self, ids: Vec<String>) -> Result<Scheduled, &'static str> {
        let ids = requested(ids)?;
        let mut out = Scheduled { scheduled: Vec::new(), skipped_fresh: Vec::new(), reader: self.reader() };
        if out.reader == Reader::GhMissing {
            return Ok(out);
        }
        let now = self.shared.clock.now();
        let queue = held(&self.queue).clone();
        let mut cache = held(&self.shared.cache);
        let (skipped, wanted): (Vec<String>, Vec<String>) =
            ids.into_iter().partition(|id| cache.busy.contains(id) || cache.items.get(id).is_some_and(|kept| fresh(kept.at, now, TTL)));
        out.skipped_fresh = skipped;
        if let (Some(queue), false) = (queue, wanted.is_empty()) {
            if queue.try_send(wanted.clone()).is_ok() {
                cache.busy.extend(wanted.iter().cloned());
                out.scheduled = wanted;
            } else {
                self.shared.linker.logger.log(LogLevel::Warn, "work items: too many refreshes wait; one is dropped");
            }
        }
        Ok(out)
    }

    #[cfg(test)]
    pub(super) fn gh_idle(&self) -> bool {
        self.shared.gh.idle()
    }

    /// How many wait for the turn of `gh`, which the session pulls share.
    #[cfg(test)]
    pub(super) fn gh_queued(&self) -> usize {
        self.shared.gh.queued()
    }

    /// Takes no more, and stops a running `gh` that does not end within `deadline`.
    pub(super) async fn close(&self, deadline: Duration) {
        drop(held(&self.queue).take());
        self.stop.cancel();
        let worker = held(&self.worker).take();
        if let Some(worker) = worker {
            if tokio::time::timeout(deadline, worker).await.is_err() {
                self.shared.linker.logger.log(LogLevel::Warn, "work items: the refresh did not end in time");
            }
        }
        self.shared.gh.close(deadline).await;
    }

    /// Whether nothing waits or is being read.
    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        held(&self.shared.cache).busy.is_empty()
    }
}

pub(super) fn fresh(at: Option<SystemTime>, now: SystemTime, ttl: Duration) -> bool {
    // A clock set back makes everything old.
    at.is_some_and(|at| now.duration_since(at).is_ok_and(|age| age < ttl))
}

impl Shared {
    async fn batch(&self, ids: &[String]) {
        self.read(ids).await;
        // Those the batch did not read, so was not told of with them.
        let left: Vec<String> = {
            let cache = &mut *held(&self.cache);
            std::mem::take(&mut cache.flipped).into_iter().filter(|item_id| cache.untold.contains(item_id)).collect()
        };
        for item_id in left {
            self.tell(&item_id).await;
        }
    }

    async fn read(&self, ids: &[String]) {
        let until = Instant::now() + self.budget;
        let wanted = self.load(ids).await;
        let now = self.clock.now();
        held(&self.cache).branches.retain(|_, (at, _)| fresh(Some(*at), now, BRANCH_TTL));
        let Some(cwd) = wanted.iter().find_map(|each| each.roots.first().map(|root| root.path.clone())) else {
            let reader = held(&self.cache).reader;
            for each in &wanted {
                self.keep(&each.item.item_id, reader, Vec::new(), HashMap::new()).await;
            }
            return;
        };
        match self.sign_in(&cwd).await {
            Ok(Reader::Ok) => {}
            Ok(reader) => {
                for each in &wanted {
                    self.keep(&each.item.item_id, reader, Vec::new(), HashMap::new()).await;
                }
                return;
            }
            // What was read stays, and is not asked for again at once.
            Err(failed) => return self.postpone(&wanted, failed),
        }
        let mut spent = Spent { branches: 0, created: 0, until };
        let listed = self.list(&wanted, &mut spent).await;
        let mut branches = HashMap::new();
        for each in &wanted {
            self.one(each, &listed, &mut branches, &mut spent).await;
        }
    }

    /// The items that exist, with their workspaces, each read once.
    async fn load(&self, ids: &[String]) -> Vec<Wanted> {
        let mut workspaces: HashMap<String, Option<Arc<Facts>>> = HashMap::new();
        let mut wanted = Vec::new();
        // Told of in one line: the ids are a client's to choose.
        let mut unread = (0_usize, Code::NotFound);
        for id in ids {
            let item = match self.linker.items.get_work_item(id).await {
                Ok(item) => item,
                Err(err) => {
                    unread = (unread.0 + 1, err.code());
                    continue;
                }
            };
            if !workspaces.contains_key(&item.workspace_id) {
                let facts = self.linker.facts(&item.workspace_id).await.map(Arc::new);
                workspaces.insert(item.workspace_id.clone(), facts);
            }
            let Some(Some(facts)) = workspaces.get(&item.workspace_id) else { continue };
            let named = |name: &String| facts.roots.iter().find(|root| root.name == *name).cloned();
            let roots = match item.roots.is_empty() {
                true => facts.roots.clone(),
                false => item.roots.iter().filter_map(named).collect(),
            };
            wanted.push(Wanted { facts: Arc::clone(facts), item, roots });
        }
        if unread.0 > 0 {
            self.linker.warn(&format!("{} items to refresh were not read", unread.0), unread.1);
        }
        wanted
    }

    async fn sign_in(&self, cwd: &str) -> Result<Reader, Failed> {
        let reader = self.signins.check(cwd.as_ref(), ALWAYS).await?;
        let cache = &mut *held(&self.cache);
        // Signing out hides the requests of every item, and signing in shows them again.
        if (cache.reader == Reader::Ok) != (reader == Reader::Ok) {
            let holding = cache.items.iter().filter(|(_, kept)| !kept.prs.is_empty());
            cache.flipped = holding.map(|(item_id, _)| item_id.clone()).collect();
            cache.untold.extend(cache.flipped.iter().cloned());
        }
        cache.reader = reader;
        Ok(reader)
    }

    /// What is held stays, when `gh` could not say whether it is signed in.
    fn postpone(&self, wanted: &[Wanted], failed: Failed) {
        self.warn("gh sign-in check", failed);
        let now = self.clock.now();
        let mut cache = held(&self.cache);
        for each in wanted {
            cache.items.entry(each.item.item_id.clone()).or_default().at = Some(now);
        }
    }

    fn warn(&self, what: &str, failed: Failed) {
        let code = if failed == Failed::TimedOut { Code::DeadlineExceeded } else { Code::Unavailable };
        self.linker.warn(&format!("{what} {}", failed.word()), code);
    }
}
