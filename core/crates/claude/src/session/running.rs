//! The session processes of one adapter, so that a host that ends stops every one of them: the
//! running ones, the ones whose handshake has not answered and the probe before a spawn.

use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::sync::{RwLock, RwLockReadGuard};
use tokio_util::sync::CancellationToken;

use super::shared::{lock, Shared};
use super::start::begin_stop;

#[derive(Default)]
pub(super) struct Running {
    /// Held shared from before the first process of a start until its session is listed.
    closed: RwLock<bool>,
    sessions: Mutex<Vec<Weak<Shared>>>,
    /// Ends the probe commands of the starts in flight.
    pub(super) closing: CancellationToken,
}

/// The right to spawn: the adapter does not finish shutting down while one is held.
pub(super) struct Admitted<'a> {
    running: &'a Running,
    _open: RwLockReadGuard<'a, bool>,
}

impl Admitted<'_> {
    pub(super) fn list(self, session: &Arc<Shared>) {
        let mut sessions = lock(&self.running.sessions);
        // A session is gone once its stop ended and its handles were dropped.
        sessions.retain(|held| held.strong_count() > 0);
        sessions.push(Arc::downgrade(session));
    }
}

impl Running {
    pub(super) async fn admit(&self) -> Result<Admitted<'_>, Error> {
        let open = self.closed.read().await;
        if *open {
            return Err(Error::new(Code::Unavailable, "the claude adapter is shutting down"));
        }
        Ok(Admitted { running: self, _open: open })
    }

    pub(super) async fn shutdown(&self, kill_after: Duration) {
        // Measured from here: the wait for the starts under way counts against it.
        let deadline = tokio::time::Instant::now() + kill_after;
        self.closing.cancel();
        *self.closed.write().await = true;
        let sessions: Vec<Arc<Shared>> = lock(&self.sessions).iter().filter_map(Weak::upgrade).collect();
        sessions.iter().for_each(begin_stop);
        let stopped = || async {
            for session in &sessions {
                session.stopped.cancelled().await;
            }
        };
        if tokio::time::timeout_at(deadline, stopped()).await.is_err() {
            for session in &sessions {
                session.hurry.cancel();
            }
            stopped().await;
        }
    }
}
