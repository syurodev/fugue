//! The snapshots of the directories of one call: several at once, in an order that lets no call take
//! every place, each by its deadline. And the prune a snapshot leaves to do.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use futures::future::join_all;
use tokio::sync::Semaphore;
use tokio::time::{timeout_at, Instant};

use super::{LeftOut, Pin, Root, Started, Turns};
use crate::error::{self, Result};
use crate::repo::{Captured, Context, Repo, Slot};

/// The turn caps the priming of a directory may take.
pub(super) const WARM_CAPS: u32 = 6;

/// What a snapshot is for, and by when it is wanted.
#[derive(Clone, Copy)]
pub(super) enum How {
    /// Around a turn: a directory that used a whole cap a moment ago is not tried.
    Turn(Instant),
    /// Priming, which may be slow.
    Warm(Instant),
}

impl How {
    fn deadline(self) -> Instant {
        match self {
            Self::Turn(at) | Self::Warm(at) => at,
        }
    }
}

/// The directories of `all` that are inside `dir`, relative to it.
fn below(dir: &Path, all: &[(String, Arc<Repo>)]) -> Vec<Vec<u8>> {
    let inside = all.iter().filter_map(|(_, repo)| repo.work_tree.strip_prefix(dir).ok());
    inside.map(|rel| rel.as_os_str().as_bytes().to_vec()).filter(|rel| !rel.is_empty()).collect()
}

/// The places one call may have at once: with more than two, some stay for other calls.
fn share(places: usize) -> usize {
    if places > 2 {
        places - (places / 4).max(1)
    } else {
        places.max(1)
    }
}

impl Turns {
    /// The places of one call.
    pub(super) fn own_places(&self) -> Semaphore {
        Semaphore::new(share(self.store.limits().concurrency))
    }

    /// Records every directory, several at once, into `pin`. What fails is noted as left out and
    /// the first failure returned.
    pub(super) async fn capture_all(&self, context: &Context, roots: &[Root], pin: &mut Pin, how: How) -> Option<Error> {
        let mut jobs = Vec::with_capacity(roots.len());
        let mut failure = None;
        let note = |label: String, err: Error, pin: &mut Pin, failure: &mut Option<Error>| {
            pin.missing.push(LeftOut { label, reason: err.to_string() });
            failure.get_or_insert(err);
        };
        for root in roots {
            match self.store.repo(&root.path) {
                Ok(repo) => {
                    repo.holds.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    pin.holders.push(Arc::clone(&repo));
                    jobs.push((root.label.clone(), repo));
                }
                Err(err) => note(root.label.clone(), err, pin, &mut failure),
            }
        }
        let id = pin.id.as_str();
        let inside: Vec<Vec<Vec<u8>>> = jobs.iter().map(|(_, repo)| below(&repo.work_tree, &jobs)).collect();
        let own = self.own_places();
        let own = match how {
            How::Turn(_) => &own,
            How::Warm(_) => &self.warming,
        };
        // All are under way at once and the permits set the pace, so one slow directory does not
        // hold back what is queued behind a finished one.
        let captures: Vec<_> = jobs
            .into_iter()
            .zip(inside)
            .map(|((label, repo), below)| async move {
                let captured = self.capture_one(context, &repo, id, Slot::Before, &below, how, own).await;
                (label, repo, below, captured)
            })
            .collect();
        for (label, repo, below, captured) in join_all(captures).await {
            match captured {
                Ok(start) => pin.roots.push(Started { label, repo, start, below }),
                Err(err) => note(label, err, pin, &mut failure),
            }
        }
        failure
    }

    /// One snapshot, in its turn and by its deadline. A directory that used a whole cap is left
    /// alone for a while, so that it does not cost every turn that long. Waiting for the
    /// repository or for a place is not the directory being slow.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn capture_one(
        &self,
        context: &Context,
        repo: &Arc<Repo>,
        id: &str,
        slot: Slot,
        below: &[Vec<u8>],
        how: How,
        own: &Semaphore,
    ) -> Result<Captured> {
        if matches!(how, How::Turn(_)) {
            self.backoff.check(&repo.work_tree, self.clock.now())?;
        }
        let mut started = None;
        let work = async {
            let closed = |_| error::internal("the snapshots are closed");
            let _own = own.acquire().await.map_err(closed)?;
            let lease = repo.lock().await?;
            let _slot = self.slots.acquire().await.map_err(closed)?;
            started = Some(Instant::now());
            repo.capture_locked(context, &lease, id, slot, below).await
        };
        let captured = timeout_at(how.deadline(), work).await.unwrap_or_else(|_| Err(error::timed_out("the turn snapshot")));
        match (&captured, how) {
            (Ok(_), _) => self.backoff.clear(&repo.work_tree),
            (Err(err), How::Turn(_)) => self.strike(err, started, &repo.work_tree),
            (Err(_), How::Warm(_)) => {}
        }
        captured
    }

    /// Leaves `dir` alone for a while when `err` came after it used a good part of a cap.
    fn strike(&self, err: &Error, started: Option<Instant>, dir: &Path) {
        let long = self.store.limits().turn_cap / 2;
        if err.code() == Code::DeadlineExceeded && started.is_some_and(|at| at.elapsed() >= long) {
            self.backoff.strike(dir, self.clock.now());
        }
    }

    /// Prunes what a rule came to cover, in those of `repos` where no snapshot can hold it. One that
    /// is not done by `deadline` is left to the next turn or clean-up.
    pub(super) async fn prune(&self, context: &Context, repos: &[Arc<Repo>], deadline: Instant) {
        for repo in repos {
            if !repo.prune_is_due(&self.live_ids()) || self.backoff.check(&repo.git_dir, self.clock.now()).is_err() {
                continue;
            }
            let mut started = None;
            let work = async {
                let lease = repo.lock().await?;
                let _slot = self.slots.acquire().await.map_err(|_| error::internal("the snapshots are closed"))?;
                started = Some(Instant::now());
                repo.judge(repo.prune_due(context, &lease, &self.live_ids()).await)
            };
            match timeout_at(deadline, work).await.unwrap_or_else(|_| Err(error::timed_out("the prune"))) {
                Ok(()) => self.backoff.clear(&repo.git_dir),
                Err(err) => self.strike(&err, started, &repo.git_dir),
            }
        }
    }
}
