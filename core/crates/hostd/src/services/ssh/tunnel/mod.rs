//! The forwards other modules open (ssh.mdx §4): one client for each configuration, shared by its
//! forwards; a listener on 127.0.0.1 for each; closed after ten idle minutes, or at once by a
//! vault lock or a change of what the client was made from. A user of `client`.

mod forward;
mod hub;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::{Code, Error};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::{CancellationToken, DropGuard};

pub(in crate::services::ssh) use hub::Connect;
#[cfg(test)]
pub(in crate::services::ssh) use hub::MAX_CHANNELS;

use crate::log::HostLogger;

/// An open forward. Dropping it closes the listener and its connections.
pub(crate) struct Forward {
    /// Always on 127.0.0.1.
    #[cfg_attr(not(test), expect(dead_code, reason = "Database (FUG-672) is its first user"))]
    pub(crate) address: SocketAddr,
    _release: DropGuard,
}

pub(crate) struct Request {
    host: String,
    port: u16,
    reply: oneshot::Sender<Result<Forward, Error>>,
}

/// The configurations the client of a tunnel is made through, its jump. It is filled as soon as
/// that is known, so that a change of the jump during a connect stops the tunnel too.
pub(super) type Through = Arc<Mutex<Vec<String>>>;

struct Handle {
    requests: mpsc::Sender<Request>,
    stop: CancellationToken,
    through: Through,
}

/// The tunnels that are open, by configuration.
#[derive(Default)]
pub(super) struct Tunnels(Mutex<HashMap<String, Handle>>);

fn closing() -> Error {
    Error::new(Code::Unavailable, "the ssh tunnel is closing")
}

impl Tunnels {
    fn handles(&self) -> MutexGuard<'_, HashMap<String, Handle>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The channel to the task of `id`, which is started with what `connect` gives when there is
    /// none.
    fn requests(&self, id: &str, connect: &impl Fn(Through) -> Connect, logger: &Arc<HostLogger>) -> mpsc::Sender<Request> {
        let mut handles = self.handles();
        if let Some(handle) = handles.get(id).filter(|handle| !handle.requests.is_closed() && !handle.stop.is_cancelled()) {
            return handle.requests.clone();
        }
        let (requests, received) = mpsc::channel(8);
        let (stop, through) = (CancellationToken::new(), Through::default());
        tokio::spawn(hub::run(connect(Arc::clone(&through)), Arc::clone(logger), received, stop.clone()));
        handles.insert(id.to_owned(), Handle { requests: requests.clone(), stop, through });
        requests
    }

    /// A forward to `host`:`port` through the client of configuration `id`.
    pub(super) async fn forward(
        &self,
        id: &str,
        host: &str,
        port: u16,
        connect: impl Fn(Through) -> Connect,
        logger: &Arc<HostLogger>,
    ) -> Result<Forward, Error> {
        // A task that is ending gives no answer; the next try starts a fresh one.
        for _ in 0..3 {
            let requests = self.requests(id, &connect, logger);
            let (reply, answer) = oneshot::channel();
            if requests.send(Request { host: host.to_owned(), port, reply }).await.is_err() {
                continue;
            }
            if let Ok(answer) = answer.await {
                return answer;
            }
        }
        Err(closing())
    }

    /// Ends every tunnel. It only cancels, so the lock guard may call it.
    pub(super) fn stop_all(&self) {
        for handle in self.handles().values() {
            handle.stop.cancel();
        }
    }

    /// Ends every tunnel whose client is made from configuration `id`: its own, and those that
    /// reach their server through it.
    pub(super) fn stop_using(&self, id: &str) {
        for (own, handle) in self.handles().iter() {
            let through = handle.through.lock().unwrap_or_else(PoisonError::into_inner);
            if own == id || through.iter().any(|jump| jump == id) {
                handle.stop.cancel();
            }
        }
    }
}
