//! The snapshots of the directories of one call: several at once, in an order that lets no call take
//! every place, each by its deadline. And the prune a snapshot leaves to do.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use futures::future::join_all;
use tokio::sync::Semaphore;
use tokio::time::{timeout_at, Instant};

use super::{LeftOut, Pin, Root, Started, Turns};
use crate::error::{self, Result};
use crate::looks::Look;
use crate::repo::{project_key, Captured, Context, Repo, Slot};

/// The turn caps the priming of a directory may take.
pub(super) const WARM_CAPS: u32 = 6;
/// The part of the turn cap a turn's start waits for a directory that is being primed.
const PRIMING_SHARE: u32 = 4;
/// The part of what remains of a turn's start that naming a directory may take: every directory is
/// named before the first is recorded, so one that is not answered for must leave the others time.
const NAMING_SHARE: u32 = 4;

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
        let note = |label: String, path: PathBuf, err: Error, pin: &mut Pin, failure: &mut Option<Error>| {
            pin.lost.push(path);
            pin.missing.push(LeftOut { label, reason: err.to_string() });
            failure.get_or_insert(err);
        };
        // All at once: a hung mount holds back its own directory only.
        let found = join_all(roots.iter().map(|root| self.locate(context, &root.path, how))).await;
        for (root, found) in roots.iter().zip(found) {
            match found {
                Ok(repo) => {
                    repo.holds.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    pin.holders.push(Arc::clone(&repo));
                    jobs.push((root.label.clone(), repo));
                }
                Err(err) => note(root.label.clone(), root.path.clone(), err, pin, &mut failure),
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
                let taken = self.clock.now();
                let captured = self.capture_one(context, &repo, id, Slot::Before, &below, how, own).await;
                (label, repo, below, taken, captured)
            })
            .collect();
        for (label, repo, below, taken, captured) in join_all(captures).await {
            match captured {
                Ok(start) => pin.roots.push(Started { label, repo, start, taken, below }),
                Err(err) => note(label, repo.work_tree.clone(), err, pin, &mut failure),
            }
        }
        failure
    }

    /// The repository of the directory `dir`, by the deadline of the call, or for a turn sooner.
    async fn locate(&self, context: &Context, dir: &Path, how: How) -> Result<Arc<Repo>> {
        if matches!(how, How::Turn(_)) {
            self.backoff.check(dir, self.clock.now())?;
        }
        let mut started = None;
        let work = async {
            let hold = self.store.looks().hold(Look::Name, dir).await?;
            started = Some(Instant::now());
            let named = dir.to_path_buf();
            let job = tokio::task::spawn_blocking(move || {
                let _hold = hold;
                project_key(&named)
            });
            let (key, real) = job.await.map_err(|_| error::internal("work on the project stopped"))??;
            self.store.repo_of(dir, key, real, &context.protected)
        };
        let by = match how {
            How::Turn(at) => {
                let now = Instant::now();
                now + at.saturating_duration_since(now) / NAMING_SHARE
            }
            How::Warm(at) => at,
        };
        let found = timeout_at(by, work).await.unwrap_or_else(|_| Err(error::timed_out("the project path")));
        if let Err(err) = &found {
            self.strike(err, started, dir);
        }
        found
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
        let priming_wait = self.store.limits().turn_cap / PRIMING_SHARE;
        let work = async {
            let closed = |_| error::internal("the snapshots are closed");
            let place = async {
                let own = own.acquire().await.map_err(closed)?;
                Ok::<_, Error>((own, repo.lock().await?))
            };
            // A turn's start waits a short while only for a directory that is being primed: one
            // that does not answer must not cost the turn its whole cap.
            let (_own, lease) = if matches!(how, How::Turn(_)) && slot == Slot::Before {
                tokio::select! {
                    biased;
                    place = place => place?,
                    () = repo.primed_for(priming_wait) => return Err(error::timed_out("the priming of the directory")),
                }
            } else {
                place.await?
            };
            let _priming = matches!(how, How::Warm(_)).then(|| repo.priming());
            let _slot = self.slots.acquire().await.map_err(closed)?;
            started = Some(Instant::now());
            repo.capture_locked(context, &lease, id, slot, below).await
        };
        let captured = timeout_at(how.deadline(), work).await.unwrap_or_else(|_| Err(error::timed_out("the turn snapshot")));
        // A priming that used up its cap counts too: the next turn would meet the same.
        match &captured {
            Ok(_) => self.backoff.clear(&repo.work_tree),
            Err(err) => self.strike(err, started, &repo.work_tree),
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
