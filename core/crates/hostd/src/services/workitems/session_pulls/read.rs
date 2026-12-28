//! What `gh` says of the requests of a session, one session at a time:
//!
//! - the sign-in, asked once every [`AUTH_TTL`];
//! - the requests whose head is the session's branch, when it is not the default one, once every
//!   [`BRANCH_TTL`];
//! - each linked request: open and draft once every [`TTL`], merged and closed once every
//!   [`SETTLED_TTL`], one that failed not for [`FAILED_TTL`].
//!
//! A read that fails changes nothing: what was last known stays.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::Code;
use fugue_vendorstore::{Session, SessionPull};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::super::gh::session::Seen;
use super::super::gh::Failed;
use super::super::pr::{time_of, Reader};
use super::super::refresh::{AUTH_TTL, BRANCH_TTL, FAILED_TTL, TTL};
use super::{held, Shared};

const SETTLED_TTL: Duration = Duration::from_secs(60 * 60);
/// The most requests and branches that are remembered.
const HELD: usize = 1024;

#[derive(Default)]
struct Known {
    title: String,
    read_at: Option<SystemTime>,
    failed_at: Option<SystemTime>,
}

#[derive(Default)]
pub(super) struct Cache {
    reader: Reader,
    signed_in_at: Option<SystemTime>,
    /// The sessions that wait for `gh` or are read.
    busy: HashSet<String>,
    /// By repository and number.
    known: HashMap<(String, i64), Known>,
    /// By session: when its branch was asked about, and whether that failed.
    branches: HashMap<String, (SystemTime, bool)>,
}

impl Cache {
    pub(super) fn reader(&self) -> Reader {
        self.reader
    }

    pub(super) fn busy(&self, session: &str) -> bool {
        self.busy.contains(session)
    }

    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        self.busy.is_empty()
    }

    fn known(&mut self, repo: &str, number: i64) -> &mut Known {
        let at = (repo.to_owned(), number);
        if self.known.len() >= HELD && !self.known.contains_key(&at) {
            let oldest = self.known.iter().min_by_key(|(_, known)| known.read_at.max(known.failed_at)).map(|(at, _)| at.clone());
            oldest.and_then(|oldest| self.known.remove(&oldest));
        }
        self.known.entry(at).or_default()
    }
}

fn fresh(at: Option<SystemTime>, now: SystemTime, ttl: Duration) -> bool {
    // A clock set back makes everything old.
    at.is_some_and(|at| now.duration_since(at).is_ok_and(|age| age < ttl))
}

/// Whether the branch of the session may have requests of its own.
fn own_branch(record: &Session) -> bool {
    !matches!(record.branch.as_str(), "" | "main" | "master")
}

impl Shared {
    pub(super) fn title(&self, repo: &str, number: i64) -> String {
        held(&self.cache).known.get(&(repo.to_owned(), number)).map(|known| known.title.clone()).unwrap_or_default()
    }

    fn stale(&self, pull: &SessionPull, now: SystemTime) -> bool {
        let cache = held(&self.cache);
        let Some(known) = cache.known.get(&(pull.repo.clone(), pull.number)) else { return true };
        let ttl = if matches!(pull.state.as_str(), "merged" | "closed") { SETTLED_TTL } else { TTL };
        !fresh(known.failed_at, now, FAILED_TTL) && !fresh(known.read_at, now, ttl)
    }

    fn branch_due(&self, record: &Session, now: SystemTime) -> bool {
        let asked = held(&self.cache).branches.get(&record.id).copied();
        own_branch(record) && !asked.is_some_and(|(at, failed)| fresh(Some(at), now, if failed { FAILED_TTL } else { BRANCH_TTL }))
    }

    /// Whether a read of the session would ask `gh` for anything.
    pub(super) fn due(&self, record: &Session, pulls: &[SessionPull]) -> bool {
        let now = self.clock.now();
        self.branch_due(record, now) || pulls.iter().any(|pull| self.stale(pull, now))
    }

    /// Puts the session in line for `gh`, once.
    pub(super) fn schedule(&self, session: &str) {
        let Some(reads) = held(&self.reads).clone() else { return };
        let mut cache = held(&self.cache);
        if !cache.busy.contains(session) && reads.try_send(session.to_owned()).is_ok() {
            cache.busy.insert(session.to_owned());
        }
    }

    pub(super) async fn reads(&self, mut queued: mpsc::Receiver<String>) {
        while let Some(session) = queued.recv().await {
            self.read(&session).await;
            held(&self.cache).busy.remove(&session);
            // After the session is no longer busy, so that a reader sees it done.
            self.vendors.pulls_changed(&session);
        }
    }

    /// The path of the session's workspace root; its worktree is not asked, since a session's
    /// files do not choose where `gh` runs.
    async fn root(&self, record: &Session) -> Option<PathBuf> {
        let workspace = self.workspaces.loaded_now(&record.workspace_id).await.ok()?;
        let missing = workspace.missing_roots;
        let root = workspace.roots.into_iter().find(|root| root.name == record.workspace_root && !missing.contains(&root.name))?;
        Some(PathBuf::from(root.path))
    }

    async fn read(&self, session: &str) {
        let Ok(record) = self.records().snapshot(session).await else { return };
        let root = self.root(&record).await;
        // A request is named to `gh` with its repository, so any directory serves for it.
        let cwd = root.clone().unwrap_or_else(|| PathBuf::from("/"));
        if !self.signed_in(&cwd).await {
            return;
        }
        let until = Instant::now() + self.budget;
        if let Some(root) = &root {
            if self.branch_due(&record, self.clock.now()) {
                let failed = !self.branch(&record, root, until).await;
                let mut cache = held(&self.cache);
                if cache.branches.len() >= HELD {
                    cache.branches.clear();
                }
                cache.branches.insert(record.id.clone(), (self.clock.now(), failed));
            }
        }
        let pulls = match self.records().session_pulls(session).await {
            Ok(pulls) => pulls,
            Err(err) => return self.warn("read the links", err.code()),
        };
        for pull in pulls {
            if !self.stale(&pull, self.clock.now()) {
                continue;
            }
            match self.gh.view(&cwd, &pull.repo, pull.number, until).await {
                Ok(seen) => self.keep(&pull.repo, pull.number, seen).await,
                // The rest is read at the next look.
                Err(Failed::Late) => return,
                Err(failed) => {
                    self.gh_failed(failed);
                    held(&self.cache).known(&pull.repo, pull.number).failed_at = Some(self.clock.now());
                }
            }
        }
    }

    async fn signed_in(&self, cwd: &Path) -> bool {
        {
            let cache = held(&self.cache);
            if fresh(cache.signed_in_at, self.clock.now(), AUTH_TTL) {
                return cache.reader == Reader::Ok;
            }
        }
        match self.gh.signed_in(cwd).await {
            Ok(signed_in) => {
                let mut cache = held(&self.cache);
                cache.reader = if signed_in { Reader::Ok } else { Reader::GhLoggedOut };
                cache.signed_in_at = Some(self.clock.now());
                signed_in
            }
            // It could not say: what was held stands.
            Err(failed) => {
                self.gh_failed(failed);
                false
            }
        }
    }

    /// Links what the session's branch is the head of. False when `gh` could not say.
    async fn branch(&self, record: &Session, root: &Path, until: Instant) -> bool {
        match self.gh.default_branch(root, until).await {
            Ok(default) if default == record.branch => return true,
            Ok(_) => {}
            Err(failed) => {
                self.gh_failed(failed);
                return false;
            }
        }
        let mut heads = match self.gh.heads(root, &record.branch, until).await {
            Ok(heads) => heads,
            Err(failed) => {
                self.gh_failed(failed);
                return false;
            }
        };
        // One opened before the session was there is not one it created.
        let born = time_of(&record.created_at);
        heads.retain(|head| !head.cross && born.is_some() && head.created_at >= born);
        heads.sort_by_key(|head| head.number);
        let mask = self.transcripts.mask();
        if mask.ready().await.is_err() {
            return false;
        }
        heads.retain(|head| mask.redact(&head.repo) == head.repo.as_str());
        let links = heads.iter().map(|head| (head.repo.clone(), head.number)).collect();
        if let Err(err) = self.records().link_pulls(&record.id, links).await {
            self.warn("link", err.code());
            return false;
        }
        for head in heads {
            self.keep(&head.repo, head.number, head.seen).await;
        }
        true
    }

    async fn keep(&self, repo: &str, number: i64, seen: Seen) {
        let pull = SessionPull {
            repo: repo.to_owned(),
            number,
            state: seen.state.to_owned(),
            additions: seen.additions,
            deletions: seen.deletions,
        };
        if let Err(err) = self.records().record_pull(pull).await {
            return self.warn("record a request", err.code());
        }
        let now = self.clock.now();
        let mut cache = held(&self.cache);
        let known = cache.known(repo, number);
        (known.title, known.read_at, known.failed_at) = (seen.title, Some(now), None);
    }

    fn gh_failed(&self, failed: Failed) {
        let code = if failed == Failed::TimedOut { Code::DeadlineExceeded } else { Code::Unavailable };
        self.warn(&format!("gh {}", failed.word()), code);
    }
}
