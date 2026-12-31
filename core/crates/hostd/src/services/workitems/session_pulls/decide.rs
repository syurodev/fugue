//! Whether what a call of a session may have created is its own: GitHub is asked when the request
//! was opened. One opened while the call ran is linked; one that is not there, or was opened at
//! another time, is forgotten; what GitHub cannot say yet waits.
//!
//! The window is the whole call with [`SKEW`] on each side, so a host clock further off than that
//! loses links.
//!
//! Callers: `read`.

use std::path::Path;
use std::time::{Duration, SystemTime};

use fugue_vault::Snapshot;
use fugue_vendorstore::{Candidate, Session};
use tokio::time::Instant;

use super::super::gh::Failed;
use super::super::pr::time_of;
use super::Shared;

/// How far GitHub's clock and this one may be apart.
const SKEW: Duration = Duration::from_secs(2 * 60);
/// How long after its call a repository that does not resolve is still waited for.
const UNRESOLVED_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Whether a request made at `created` was made while the call ran.
fn made_during(created: Option<SystemTime>, call: &Candidate) -> bool {
    let (Some(created), Some(start), Some(end)) = (created, time_of(&call.started_at), time_of(&call.ended_at)) else { return false };
    let after = start.checked_sub(SKEW).is_none_or(|from| created >= from);
    after && end.checked_add(SKEW).is_none_or(|to| created <= to)
}

impl Shared {
    /// Asks GitHub about what the session's calls may have created; true when one of them is a
    /// new link. What it cannot say yet waits, and is not asked again for [`FAILED_TTL`].
    pub(super) async fn decide(&self, record: &Session, cwd: &Path, under: &Snapshot, until: Instant) -> bool {
        let noted = match self.records().candidates(&record.id).await {
            Ok(noted) => noted,
            Err(err) => {
                self.warn("read what is not decided", err.code());
                return false;
            }
        };
        let open = || self.open(under);
        let mut changed = false;
        for call in &noted {
            if self.failed_lately(&call.repo, call.number) {
                continue;
            }
            if !self.open(under) {
                break;
            }
            match self.gh.view(cwd, &call.repo, call.number, until, &open).await {
                Ok(seen) if seen.created_at.is_some() => {
                    changed |= self.seen_after_all(&record.id, &call.repo, call.number);
                    let created = made_during(seen.created_at, call).then(|| self.spelled(call, seen.repo.as_deref()));
                    if self.settle(record, call, created.clone(), under).await {
                        changed = true;
                        self.keep(created.as_deref().unwrap_or(&call.repo), call.number, seen, under).await;
                    }
                }
                Err(Failed::Late | Failed::Withdrawn) => break,
                Err(Failed::NoRequest) => {
                    changed |= self.seen_after_all(&record.id, &call.repo, call.number);
                    self.settle(record, call, None, under).await;
                }
                said => {
                    let failed = said.err().unwrap_or(Failed::Malformed);
                    self.gh_failed(failed);
                    self.failed_now(&call.repo, call.number, under);
                    let unresolved = failed == Failed::NoRepository;
                    let now = self.clock.now();
                    let old = time_of(&call.ended_at).and_then(|end| end.checked_add(UNRESOLVED_AGE)).is_some_and(|until| now > until);
                    let forgotten = match self.records().tried(under, &record.id, &call.repo, call.number, unresolved, old).await {
                        Ok(forgotten) => forgotten,
                        Err(err) => {
                            self.warn("note an ask", err.code());
                            false
                        }
                    };
                    // What the card says of it goes with the candidate.
                    if forgotten {
                        changed |= self.seen_after_all(&record.id, &call.repo, call.number);
                    } else if unresolved {
                        changed |= self.not_seen(&record.id, &call.repo, call.number, under);
                    }
                }
            }
        }
        changed
    }

    /// The repository as GitHub spells it, when that is the candidate's in another case and no
    /// protected value; else as the call printed it.
    fn spelled(&self, call: &Candidate, said: Option<&str>) -> String {
        let mask = self.transcripts.mask();
        let said = said.filter(|said| said.eq_ignore_ascii_case(&call.repo) && mask.redact(said) == *said);
        said.unwrap_or(&call.repo).to_owned()
    }

    /// Makes the candidate a link under the name `created`, or forgets it; true when it became one.
    /// Another session that had it by the branch alone no longer does.
    async fn settle(&self, record: &Session, call: &Candidate, created: Option<String>, under: &Snapshot) -> bool {
        if !self.open(under) {
            return false;
        }
        match self.records().decide(under, &record.id, &call.repo, call.number, created).await {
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
