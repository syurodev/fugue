//! What `gh` says of the requests of a session, one session at a time:
//!
//! - the sign-in, asked once every [`AUTH_TTL`];
//! - each request a call may have created, until `gh` says whether it was: it is then a link, or
//!   forgotten;
//! - when a client asks with `refresh` (a card that opens, a transcript that shows such a row), the
//!   branch rule: for a session with a linked worktree of its own, on
//!   a branch that is not the default one, the requests of the signed-in user whose head is that
//!   branch and that were opened after the session, once every [`BRANCH_TTL`];
//! - each linked request: open and draft once every [`TTL`], merged and closed once every
//!   [`SETTLED_TTL`], one that failed not for [`FAILED_TTL`]; one not merged also after a change
//!   the session made (`changes`).
//!
//! A read that fails changes nothing: what was last known stays. No read starts while the vault
//! is locked, nothing is answered or written under a later epoch than the one a read started in,
//! and no title is kept after a lock. A `gh` whose turn came just before a lock may still be
//! starting: the launcher has no check before its fork.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::Code;
use fugue_vault::Snapshot;
use fugue_vendorstore::{Candidate, Session, SessionPull};
use tokio::time::Instant;

use super::super::gh::session::Seen;
use super::super::gh::Failed;
use super::super::pr::{time_of, Reader};
use super::super::refresh::{fresh, BRANCH_TTL, FAILED_TTL, TTL};
use super::{held, Shared};
use crate::config::LogLevel;

const SETTLED_TTL: Duration = Duration::from_secs(60 * 60);
/// The most requests and branches that are remembered.
pub(super) const HELD: usize = 1024;

/// Why the branch rule did not run to its end.
enum Stopped {
    Locked,
    Failed,
}

#[derive(Default)]
struct Known {
    title: String,
    read_at: Option<SystemTime>,
    failed_at: Option<SystemTime>,
}

/// What a session that is in line for `gh`, or being read, was asked for.
#[derive(Default)]
pub(super) struct Asked {
    /// The branch rule too: a card asked.
    branch: bool,
    /// The session may have moved a request: those not merged are read however fresh.
    pub(super) changed: bool,
    /// Asked again while it was read.
    again: bool,
}

#[derive(Default)]
pub(super) struct Cache {
    /// The sessions that wait for `gh` or are read.
    pub(super) busy: HashMap<String, Asked>,
    /// By repository and number.
    known: HashMap<(String, i64), Known>,
    /// By session: when its branch was asked about, and whether that failed.
    branches: HashMap<String, (SystemTime, bool)>,
    /// By session: the requests no account could see.
    pub(super) unseen: HashMap<String, HashSet<(String, i64)>>,
}

impl Cache {
    /// The titles go, and the reads that were in line.
    pub(super) fn wipe(&mut self, queued: &[String]) {
        for session in queued {
            self.busy.remove(session);
        }
        self.known.clear();
        self.branches.clear();
        self.unseen.clear();
    }

    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        self.busy.is_empty()
    }

    fn known(&mut self, repo: &str, number: i64) -> &mut Known {
        let at = at(repo, number);
        if self.known.len() >= HELD && !self.known.contains_key(&at) {
            let oldest = self.known.iter().min_by_key(|(_, known)| known.read_at.max(known.failed_at)).map(|(at, _)| at.clone());
            oldest.and_then(|oldest| self.known.remove(&oldest));
        }
        self.known.entry(at).or_default()
    }
}

/// The key of a request: GitHub takes a name in any case.
pub(super) fn at(repo: &str, number: i64) -> (String, i64) {
    (repo.to_ascii_lowercase(), number)
}

/// Whether the branch of the session may have requests of its own: it works in a linked worktree,
/// not in the checkout its user works in too.
fn own_branch(record: &Session) -> bool {
    !record.worktree_path.is_empty() && !record.branch.is_empty()
}

impl Shared {
    pub(super) fn title(&self, repo: &str, number: i64) -> String {
        held(&self.waiting.cache).known.get(&at(repo, number)).map(|known| known.title.clone()).unwrap_or_default()
    }

    fn stale(&self, pull: &SessionPull, now: SystemTime) -> bool {
        let cache = held(&self.waiting.cache);
        let Some(known) = cache.known.get(&at(&pull.repo, pull.number)) else { return true };
        let ttl = if matches!(pull.state.as_str(), "merged" | "closed") { SETTLED_TTL } else { TTL };
        // A link that was never read is read, though another session's was a moment ago.
        !fresh(known.failed_at, now, FAILED_TTL) && (pull.state.is_empty() || !fresh(known.read_at, now, ttl))
    }

    fn branch_due(&self, record: &Session, now: SystemTime) -> bool {
        let asked = held(&self.waiting.cache).branches.get(&record.id).copied();
        own_branch(record) && !asked.is_some_and(|(at, failed)| fresh(Some(at), now, if failed { FAILED_TTL } else { BRANCH_TTL }))
    }

    pub(super) fn failed_lately(&self, repo: &str, number: i64) -> bool {
        let failed_at = held(&self.waiting.cache).known.get(&at(repo, number)).and_then(|known| known.failed_at);
        fresh(failed_at, self.clock.now(), FAILED_TTL)
    }

    /// Holds the next ask back, unless the vault locked since `under` and emptied the cache.
    pub(super) fn failed_now(&self, repo: &str, number: i64, under: &Snapshot) {
        let mut cache = held(&self.waiting.cache);
        if self.open(under) {
            cache.known(repo, number).failed_at = Some(self.clock.now());
        }
    }

    /// Whether a read of the session would ask `gh` for anything.
    pub(super) fn due(&self, record: &Session, pulls: &[SessionPull], noted: &[Candidate]) -> bool {
        let now = self.clock.now();
        // A card that shows how to sign in looks again; the answer holds for its own time.
        self.signins.reader() != Reader::Ok
            || self.branch_due(record, now)
            || pulls.iter().any(|pull| self.stale(pull, now))
            || noted.iter().any(|call| !self.failed_lately(&call.repo, call.number))
    }

    /// Puts the session in line for `gh`, once; one that is being read is read again after it.
    /// With `branch`, the branch rule runs too.
    pub(super) fn schedule(&self, session: &str, branch: bool) {
        self.line_up(session, |asked| asked.branch |= branch);
    }

    pub(super) fn line_up(&self, session: &str, add: impl FnOnce(&mut Asked)) {
        let mut cache = held(&self.waiting.cache);
        if let Some(asked) = cache.busy.get_mut(session) {
            add(asked);
            asked.again = true;
        } else if self.waiting.reads.push(session.to_owned()).is_ok() {
            let mut asked = Asked::default();
            add(&mut asked);
            cache.busy.insert(session.to_owned(), asked);
        } else {
            self.logger.log(LogLevel::Warn, "session pull requests: too many reads wait; a session is read when its card opens");
        }
    }

    pub(super) async fn reads(&self) {
        while let Some(session) = self.waiting.reads.pop().await {
            loop {
                let asked = held(&self.waiting.cache).busy.get_mut(&session).map(std::mem::take);
                let Some(Asked { branch, changed, .. }) = asked else { break };
                if self.read(&session, branch, changed).await {
                    self.vendors.pulls_changed(&session);
                }
                let mut cache = held(&self.waiting.cache);
                if !cache.busy.get(&session).is_some_and(|asked| asked.again) {
                    cache.busy.remove(&session);
                    break;
                }
            }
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

    /// Whether what a card or a row shows of the session changed.
    async fn read(&self, session: &str, with_branch: bool, moved: bool) -> bool {
        let under = self.vault.snapshot();
        // Not even the sign-in is asked for a change that can have moved nothing.
        if !self.open(&under) || (moved && !with_branch && self.settled(session).await) {
            return false;
        }
        let Ok(record) = self.records().snapshot(session).await else { return false };
        let root = self.root(&record).await;
        // A request is named to `gh` with its repository, so any directory serves for it.
        let cwd = root.clone().unwrap_or_else(|| PathBuf::from("/"));
        if !self.open(&under) {
            return false;
        }
        let was = self.signins.reader();
        let open = || self.open(&under);
        let signed_in = match self.signins.check(&cwd, &open).await {
            Ok(reader) => reader == Reader::Ok,
            Err(Failed::Withdrawn) => return false,
            // It could not say: what was held stands.
            Err(failed) => {
                self.gh_failed(failed);
                return false;
            }
        };
        let mut changed = self.signins.reader() != was;
        if !signed_in {
            return changed;
        }
        let until = Instant::now() + self.budget;
        changed |= self.decide(&record, &cwd, &under, until).await;
        if let Some(root) = root.filter(|_| with_branch && self.branch_due(&record, self.clock.now())) {
            let asked = match self.branch(&record, &root, &under, until).await {
                Ok(linked) => {
                    changed |= linked;
                    Some(false)
                }
                Err(Stopped::Locked) => return changed,
                Err(Stopped::Failed) => Some(true),
            };
            if let Some(failed) = asked {
                let mut cache = held(&self.waiting.cache);
                // As in `keep`: a lock emptied the cache, and it stays so.
                if self.open(&under) {
                    if cache.branches.len() >= HELD {
                        cache.branches.clear();
                    }
                    cache.branches.insert(record.id.clone(), (self.clock.now(), failed));
                }
            }
        }
        let pulls = match self.records().session_pulls(session).await {
            Ok(pulls) => pulls,
            Err(err) => {
                self.warn("read the links", err.code());
                return changed;
            }
        };
        for pull in pulls {
            if !self.stale(&pull, self.clock.now()) && !(moved && self.may_have_moved(&pull)) {
                continue;
            }
            if !self.open(&under) {
                break;
            }
            match self.gh.view(&cwd, &pull.repo, pull.number, until, &open).await {
                Ok(seen) => {
                    changed |= self.seen_after_all(session, &pull.repo, pull.number);
                    changed |= self.keep(&pull.repo, pull.number, seen, &under).await;
                }
                // The rest is read at the next look.
                Err(Failed::Late | Failed::Withdrawn) => break,
                Err(failed) => {
                    self.gh_failed(failed);
                    self.failed_now(&pull.repo, pull.number, &under);
                    changed |= failed == Failed::NoRepository && self.not_seen(session, &pull.repo, pull.number, &under);
                }
            }
        }
        changed
    }

    /// When each session of the worktree and branch made after `record` was made.
    async fn born_after(&self, record: &Session) -> Result<Vec<SystemTime>, Stopped> {
        let sessions = self.records().sessions_on(&record.worktree_path, &record.branch).await.map_err(|err| {
            self.warn("list the sessions of a branch", err.code());
            Stopped::Failed
        })?;
        let born = |at: &str, id: &str| time_of(at).map(|at| (at, id.to_owned()));
        let own = born(&record.created_at, &record.id);
        Ok(sessions.iter().filter_map(|(id, at)| born(at, id)).filter(|other| Some(other) > own.as_ref()).map(|(at, _)| at).collect())
    }

    /// Links what the session's branch is the head of; true when one of them is new to it or reads
    /// differently.
    async fn branch(&self, record: &Session, root: &Path, under: &Snapshot, until: Instant) -> Result<bool, Stopped> {
        let failed = |failed| match failed {
            Failed::Withdrawn => Stopped::Locked,
            failed => {
                self.gh_failed(failed);
                Stopped::Failed
            }
        };
        let open = || self.open(under);
        if !self.open(under) {
            return Err(Stopped::Locked);
        }
        match self.gh.default_branch(root, until, &open).await {
            Ok(default) if default == record.branch => return Ok(false),
            Ok(_) => {}
            // No repository of GitHub: an answer, kept as one.
            Err(Failed::NotGitHub) => return Ok(false),
            Err(err) => return Err(failed(err)),
        }
        if !self.open(under) {
            return Err(Stopped::Locked);
        }
        let mut heads = self.gh.heads(root, &record.branch, until, &open).await.map_err(failed)?;
        // A request is that of the last session of the worktree and branch made before it was opened.
        let born = time_of(&record.created_at);
        let later = self.born_after(record).await?;
        heads.retain(|head| {
            let taken = later.iter().any(|at| head.seen.created_at >= Some(*at));
            !head.cross && born.is_some() && head.seen.created_at >= born && !taken
        });
        // Nor one that another session created by its own call.
        let listed = heads.iter().map(|head| (head.repo.clone(), head.number)).collect();
        let taken = self.records().created_elsewhere(&record.id, listed).await.map_err(|err| {
            self.warn("read who created the pull requests", err.code());
            Stopped::Failed
        })?;
        heads.retain(|head| !taken.iter().any(|(repo, number)| *number == head.number && *repo == head.repo));
        heads.sort_by_key(|head| head.number);
        let mask = self.transcripts.mask();
        if !self.open(under) || mask.ready().await.is_err() {
            return Err(Stopped::Locked);
        }
        heads.retain(|head| mask.redact(&head.repo) == head.repo.as_str());
        if !self.open(under) {
            return Err(Stopped::Locked);
        }
        let links = heads.iter().map(|head| (head.repo.clone(), head.number)).collect();
        let mut changed = match self.records().link_pulls(under, &record.id, links).await {
            Ok(added) => added > 0,
            Err(err) => {
                self.warn("link", err.code());
                return Err(Stopped::Failed);
            }
        };
        for head in heads {
            changed |= self.keep(&head.repo, head.number, head.seen, under).await;
        }
        Ok(changed)
    }

    /// Writes what `gh` said, unless the vault locked since `under`; true when it is news.
    pub(super) async fn keep(&self, repo: &str, number: i64, seen: Seen, under: &Snapshot) -> bool {
        let pull = SessionPull {
            repo: repo.to_owned(),
            number,
            state: seen.state.to_owned(),
            additions: seen.additions,
            deletions: seen.deletions,
        };
        if !self.open(under) {
            return false;
        }
        let changed = match self.records().record_pull(under, pull).await {
            Ok(changed) => changed,
            Err(err) => {
                self.warn("record a request", err.code());
                return false;
            }
        };
        let now = self.clock.now();
        let mut cache = held(&self.waiting.cache);
        // Looked at under the cache's lock, which the lock guard takes to empty it.
        if !self.open(under) {
            return changed;
        }
        let known = cache.known(repo, number);
        let retitled = known.title != seen.title;
        (known.title, known.read_at, known.failed_at) = (seen.title, Some(now), None);
        changed || retitled
    }

    pub(super) fn gh_failed(&self, failed: Failed) {
        let code = if failed == Failed::TimedOut { Code::DeadlineExceeded } else { Code::Unavailable };
        self.warn(&format!("gh {}", failed.word()), code);
    }
}
