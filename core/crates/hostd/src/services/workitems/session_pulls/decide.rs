//! Whether what a call of a session may have created is its own: GitHub is asked when the request
//! was opened and by whom. A request of the session's repository, opened by the signed-in user
//! while the call ran, is linked; anything else GitHub could say about is forgotten.
//!
//! Callers: `read`.

use std::path::Path;
use std::time::{Duration, SystemTime};

use fugue_vault::Snapshot;
use fugue_vendorstore::{Candidate, Session};
use tokio::time::Instant;

use super::super::gh::Failed;
use super::super::pr::time_of;
use super::super::refresh::{fresh, AUTH_TTL};
use super::{held, Shared};

/// How far GitHub's clock and this one may be apart.
const SKEW: Duration = Duration::from_secs(2 * 60);

/// Whether a request made at `created` was made while the call ran.
fn made_during(created: Option<SystemTime>, call: &Candidate) -> bool {
    let (Some(created), Some(start), Some(end)) = (created, time_of(&call.started_at), time_of(&call.ended_at)) else { return false };
    let after = start.checked_sub(SKEW).is_none_or(|from| created >= from);
    after && end.checked_add(SKEW).is_none_or(|to| created <= to)
}

impl Shared {
    /// Asks GitHub about what the session's calls may have created; true when one of them is a
    /// new link. What it cannot say yet waits, and is not asked again for [`FAILED_TTL`].
    pub(super) async fn decide(&self, record: &Session, root: &Path, under: &Snapshot, until: Instant) -> bool {
        let mut noted = match self.records().candidates(&record.id).await {
            Ok(noted) => noted,
            Err(err) => {
                self.warn("read what is not decided", err.code());
                return false;
            }
        };
        noted.retain(|call| !self.failed_lately(&call.repo, call.number));
        if noted.is_empty() || !self.open(under) {
            return false;
        }
        let open = || self.open(under);
        let all_wait = |failed| {
            if !matches!(failed, Failed::Withdrawn | Failed::Late) {
                self.gh_failed(failed);
                noted.iter().for_each(|call| self.failed_now(&call.repo, call.number));
            }
        };
        // Only a request of the repository the session works in may be its own.
        let own = match self.gh.repository(root, until, &open).await {
            Ok(repository) => Some(repository.name),
            Err(Failed::NotGitHub) => None,
            Err(failed) => {
                all_wait(failed);
                return false;
            }
        };
        let (mut named, elsewhere): (Vec<_>, Vec<_>) =
            noted.iter().partition(|call| own.as_ref().is_some_and(|own| own.eq_ignore_ascii_case(&call.repo)));
        for call in elsewhere {
            self.settle(record, call, false, under).await;
        }
        if named.is_empty() {
            return false;
        }
        let login = match self.login(root, under, until).await {
            Ok(login) => login,
            Err(failed) => {
                all_wait(failed);
                return false;
            }
        };
        let mut changed = false;
        for call in named.drain(..) {
            if !self.open(under) {
                break;
            }
            match self.gh.view(root, &call.repo, call.number, until, &open).await {
                Ok(seen) if seen.created_at.is_some() => {
                    let created = seen.author.eq_ignore_ascii_case(&login) && made_during(seen.created_at, call);
                    if self.settle(record, call, created, under).await {
                        changed = true;
                        self.keep(&call.repo, call.number, seen, under).await;
                    }
                }
                Err(Failed::Late | Failed::Withdrawn) => break,
                said => {
                    self.gh_failed(said.err().unwrap_or(Failed::Malformed));
                    self.failed_now(&call.repo, call.number);
                }
            }
        }
        changed
    }

    /// The signed-in user, as `--author=@me` of the branch rule takes it.
    async fn login(&self, root: &Path, under: &Snapshot, until: Instant) -> Result<String, Failed> {
        let held_login = held(&self.waiting.cache).login.clone();
        if let Some((_, login)) = held_login.filter(|(at, _)| fresh(Some(*at), self.clock.now(), AUTH_TTL)) {
            return Ok(login);
        }
        let login = self.gh.viewer(root, until, &|| self.open(under)).await?;
        let mut cache = held(&self.waiting.cache);
        if self.open(under) {
            cache.login = Some((self.clock.now(), login.clone()));
        }
        Ok(login)
    }

    /// Makes the candidate a link, or forgets it; true when it became one. Another session of the
    /// worktree that had it by the branch alone no longer does.
    async fn settle(&self, record: &Session, call: &Candidate, created: bool, under: &Snapshot) -> bool {
        if !self.open(under) {
            return false;
        }
        match self.records().decide(&record.id, &call.repo, call.number, created).await {
            Ok(None) => false,
            Ok(Some(others)) => {
                others.iter().for_each(|other| self.vendors.pulls_changed(other));
                true
            }
            Err(err) => {
                self.warn("decide on a request", err.code());
                false
            }
        }
    }
}
