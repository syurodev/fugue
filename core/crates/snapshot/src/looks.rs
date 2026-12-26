//! Work on the files of a work tree, off the async threads. On a hung mount such a call never
//! returns and no timeout ends it, so each directory has at most one of each [`Look`] out, and all
//! of them together at most [`AT_ONCE`]: the pool of blocking threads is never used up. A caller
//! waits under its own deadline, and not at all for one that has been out for a whole turn cap.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use crate::error::{self, Result};

pub(crate) const AT_ONCE: usize = 32;

/// What a directory is looked at for. Each kind has its own turn, so that a long read of a
/// directory, as its priming, holds up neither the search of it nor the naming of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Look {
    /// Where a path leads and whether it is there.
    Name,
    /// The search for the repositories inside.
    Search,
    /// The reads of a snapshot, which the repository lock orders already.
    Read,
    /// Where the links of a home's dot entries lead: one that does not answer holds up the
    /// snapshots of that home alone.
    Links,
}

/// One directory: its turn, and since when the one who has it has had it.
struct Place {
    one: Arc<Semaphore>,
    since: Mutex<Option<Instant>>,
}

impl Place {
    fn since(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.since.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The right to work on one directory. A blocking closure owns it, so it is free again only when
/// the work really ended, not when its caller gave up.
pub(crate) struct Hold {
    place: Arc<Place>,
    _one: OwnedSemaphorePermit,
    _all: OwnedSemaphorePermit,
}

impl Drop for Hold {
    fn drop(&mut self) {
        *self.place.since() = None;
    }
}

pub(crate) struct Looks {
    all: Arc<Semaphore>,
    each: Mutex<HashMap<(Look, PathBuf), Arc<Place>>>,
    /// A call out for longer than this is taken not to return.
    stale: Duration,
}

impl Looks {
    pub(crate) fn new(stale: Duration) -> Self {
        Self { all: Arc::new(Semaphore::new(AT_ONCE)), each: Mutex::default(), stale }
    }

    fn place(&self, look: Look, dir: &Path) -> Arc<Place> {
        let mut each = self.each.lock().unwrap_or_else(PoisonError::into_inner);
        let new = || Arc::new(Place { one: Arc::new(Semaphore::new(1)), since: Mutex::default() });
        Arc::clone(each.entry((look, dir.to_path_buf())).or_insert_with(new))
    }

    /// Waits for the turn on `dir`.
    pub(crate) async fn hold(&self, look: Look, dir: &Path) -> Result<Hold> {
        let place = self.place(look, dir);
        if place.since().is_some_and(|since| since.elapsed() >= self.stale) {
            return Err(Error::new(Code::Unavailable, "snapshot: an earlier read of the directory has not returned"));
        }
        let closed = |_| error::internal("the snapshots are closed");
        let one = Arc::clone(&place.one).acquire_owned().await.map_err(closed)?;
        let all = Arc::clone(&self.all).acquire_owned().await.map_err(closed)?;
        *place.since() = Some(Instant::now());
        Ok(Hold { place, _one: one, _all: all })
    }

    /// Runs `work`, which reads in `dir`, on a blocking thread.
    pub(crate) async fn run<T: Send + 'static>(&self, look: Look, dir: &Path, work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
        let hold = self.hold(look, dir).await?;
        let job = tokio::task::spawn_blocking(move || {
            let _hold = hold;
            work()
        });
        job.await.map_err(|_| error::internal("work on the project stopped"))
    }
}
