//! The pull requests of the items a client asked about, held in memory: the port of
//! `workitems_pr.go`. Nothing is read on a timer: only `RefreshWorkItems` starts `gh`, one at a
//! time, on one task.
//!
//! - An item read less than [`TTL`] ago, or waiting to be read, is skipped.
//! - A repository listed less than [`TTL`] ago is not listed again, the sign-in is asked for
//!   once every [`AUTH_TTL`], and a linked branch once every [`BRANCH_TTL`].
//! - The journal hears of an item only when what a client is shown of it changed.
//! - [`Refresher::close`] drops what waits and stops the running `gh`.
//!
//! Callers: `rpc` and `mod`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::Code;
use fugue_workitems::WorkItem;
use fugue_workspace::Root;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

mod listing;

use super::gh::{Failed, Gh};
use super::link_rules::{branch_of, Facts, Linker};
use super::matching::{branch_matches, linked_branches, matches, merge, other_requests, sorted, ByNumber};
use super::pr::{valid_branch, PullRequest, Reader};
use crate::config::LogLevel;

pub(super) const TTL: Duration = Duration::from_secs(60);
pub(super) const AUTH_TTL: Duration = Duration::from_secs(5 * 60);
pub(super) const BRANCH_TTL: Duration = Duration::from_secs(10 * 60);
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

#[derive(Default)]
struct Listing {
    at: Option<SystemTime>,
    prs: Arc<Vec<PullRequest>>,
    elsewhere: bool,
    /// The head and title of each request the items were linked by.
    seen: BTreeMap<(String, i32), (String, String)>,
}

/// What one `gh pr list --head` gave, and when.
type BranchRead = (SystemTime, Arc<Vec<PullRequest>>);

#[derive(Default)]
struct Cache {
    reader: Reader,
    signed_in_at: Option<SystemTime>,
    busy: HashSet<String>,
    items: HashMap<String, Kept>,
    roots: HashMap<String, Listing>,
    branches: HashMap<(String, String), BranchRead>,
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
#[derive(Default)]
struct Spent {
    branches: usize,
    created: usize,
}

/// What `RefreshWorkItems` answers.
pub(super) struct Scheduled {
    pub(super) scheduled: Vec<String>,
    pub(super) skipped_fresh: Vec<String>,
    pub(super) reader: Reader,
}

struct Shared {
    linker: Arc<Linker>,
    gh: Gh,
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
    /// Starts the task that reads. `clock` says how old what is held is.
    pub(super) fn start(linker: Arc<Linker>, gh: Gh, clock: Arc<dyn Clock>) -> Self {
        let shared = Arc::new(Shared { linker, gh, clock, cache: Mutex::default() });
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
                    });
                }
            };
            // Dropping the work stops the running `gh`.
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

    /// Takes no more and stops the running `gh`.
    pub(super) async fn close(&self, deadline: Duration) {
        drop(held(&self.queue).take());
        self.stop.cancel();
        let worker = held(&self.worker).take();
        if let Some(worker) = worker {
            if tokio::time::timeout(deadline, worker).await.is_err() {
                self.shared.linker.logger.log(LogLevel::Warn, "work items: the refresh did not end in time");
            }
        }
    }

    /// Whether nothing waits or is being read.
    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        held(&self.shared.cache).busy.is_empty()
    }
}

fn fresh(at: Option<SystemTime>, now: SystemTime, ttl: Duration) -> bool {
    // A clock set back makes everything old.
    at.is_some_and(|at| now.duration_since(at).is_ok_and(|age| age < ttl))
}

impl Shared {
    async fn batch(&self, ids: &[String]) {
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
        let mut spent = Spent::default();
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
        for id in ids {
            let item = match self.linker.items.get_work_item(id).await {
                Ok(item) => item,
                Err(err) => {
                    self.linker.warn("read an item to refresh", err.code());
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
        wanted
    }

    async fn sign_in(&self, cwd: &str) -> Result<Reader, Failed> {
        {
            let cache = held(&self.cache);
            if fresh(cache.signed_in_at, self.clock.now(), AUTH_TTL) {
                return Ok(cache.reader);
            }
        }
        let signed_in = self.gh.signed_in(cwd.as_ref()).await?;
        let reader = if signed_in { Reader::Ok } else { Reader::GhLoggedOut };
        let mut cache = held(&self.cache);
        (cache.reader, cache.signed_in_at) = (reader, Some(self.clock.now()));
        Ok(reader)
    }

    fn postpone(&self, wanted: &[Wanted], failed: Failed) {
        self.warn(failed);
        let now = self.clock.now();
        let mut cache = held(&self.cache);
        for each in wanted {
            cache.items.entry(each.item.item_id.clone()).or_default().at = Some(now);
        }
    }

    fn warn(&self, failed: Failed) {
        let code = if failed == Failed::TimedOut { Code::DeadlineExceeded } else { Code::Unavailable };
        self.linker.warn(&format!("gh {}", failed.word()), code);
    }

    async fn one(
        &self,
        wanted: &Wanted,
        listed: &HashMap<String, Listed>,
        current: &mut HashMap<String, Option<String>>,
        spent: &mut Spent,
    ) {
        let (item, facts) = (&wanted.item, &wanted.facts);
        let before = held(&self.cache).items.get(&item.item_id).map(|kept| kept.by_root.clone()).unwrap_or_default();
        let (mut all, mut by_root) = (ByNumber::new(), HashMap::new());
        for root in &wanted.roots {
            let prs = match listed.get(&root.path) {
                Some(Listed::Prs(prs)) => prs,
                Some(Listed::Elsewhere) => continue,
                _ => {
                    if let Some(prs) = before.get(&root.path) {
                        merge(&mut all, prs);
                        by_root.insert(root.path.clone(), prs.clone());
                    }
                    continue;
                }
            };
            if !current.contains_key(&root.path) {
                current.insert(root.path.clone(), branch_of(&root.path).await);
            }
            let checked_out = current.get(&root.path).and_then(Option::as_deref).filter(|branch| branch_matches(branch, item.key()));
            let linked = linked_branches(item, &root.name);
            let mut mine = ByNumber::new();
            merge(&mut mine, prs.iter().filter(|pr| matches(pr, item.key(), facts, &linked, checked_out)));
            for branch in &linked {
                if !valid_branch(branch) || prs.iter().any(|pr| pr.head == *branch) {
                    continue;
                }
                match self.branch(&root.path, branch, facts, spent).await {
                    Some(found) => merge(&mut mine, found.iter()),
                    None => merge(&mut mine, before.get(&root.path).into_iter().flatten().filter(|pr| pr.head == *branch)),
                }
            }
            let mine = sorted(mine);
            merge(&mut all, &mine);
            by_root.insert(root.path.clone(), mine);
        }
        self.keep(&item.item_id, Reader::Ok, sorted(all), by_root).await;
    }

    /// Holds what was read of an item and tells the journal if a client is shown something else.
    async fn keep(&self, item_id: &str, reader: Reader, prs: Vec<PullRequest>, by_root: HashMap<String, Vec<PullRequest>>) {
        let changed = {
            let mut cache = held(&self.cache);
            let changed = match cache.items.get(item_id) {
                Some(kept) => kept.reader != reader || other_requests(&kept.prs, &prs),
                None => reader != Reader::Ok || !prs.is_empty(),
            };
            let kept = Kept { at: Some(self.clock.now()), reader, prs, by_root };
            cache.items.insert(item_id.to_owned(), kept);
            changed
        };
        if changed {
            if let Err(err) = self.linker.items.record_pr_updated(item_id).await {
                self.linker.warn("tell of new pull requests", err.code());
            }
        }
    }
}
