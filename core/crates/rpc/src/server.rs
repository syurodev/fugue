//! Unix-domain-socket ConnectRPC server enforcing private permissions, peer UID auth, bounded
//! resources and graceful drain.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::budget::Budget;
use crate::connection::{self, Connection, StreamTasks};
use crate::error::{ErrorCode, RpcError, RpcResult};
use crate::fs_trust::{clear_stale_socket, current_euid, remove_file_if_exists, set_socket_mode, verify_private_dir};
use crate::hooks::{ConnectionHooks, Refusal, Refusals};
use crate::peer::{ConnMeta, ConnectionId, PeerCred};
use crate::router::RpcRouter;
use crate::server_config::UnixServerConfig;

/// Connections served at once; further ones are closed at accept. Every client holds one leased
/// connection, so this is far above real use and only bounds a runaway local process.
pub const MAX_CONNECTIONS: usize = 256;

/// Broadcast handle used to trigger graceful (or forced) shutdown of a [`BoundUnixServer`].
#[derive(Debug, Clone)]
pub struct ShutdownHandle {
    tx: watch::Sender<Option<bool>>,
}

impl ShutdownHandle {
    /// Creates a new shutdown handle and receiver pair.
    pub fn new() -> (Self, watch::Receiver<Option<bool>>) {
        let (tx, rx) = watch::channel(None);
        (Self { tx }, rx)
    }

    /// Triggers shutdown. Subsequent calls are idempotent. `force = true` does not wait for the
    /// drain: connections still get up to `FORCED_FLUSH` (500 ms) to write the replies in hand.
    pub fn trigger(&self, force: bool) {
        let _ = self.tx.send_if_modified(|cur| match *cur {
            Some(true) => false,
            Some(false) if !force => false,
            _ => {
                *cur = Some(force);
                true
            }
        });
    }

    /// Returns whether shutdown has already been requested.
    pub fn is_triggered(&self) -> bool {
        self.tx.borrow().is_some()
    }
}

impl Default for ShutdownHandle {
    fn default() -> Self {
        Self::new().0
    }
}

/// Bound Unix domain socket listener ready to serve a [`RpcRouter`] with peer UID verification.
pub struct BoundUnixServer {
    listener: UnixListener,
    config: UnixServerConfig,
    expected_uid: u32,
    next_conn_id: AtomicU64,
}

impl BoundUnixServer {
    /// Verifies the private parent directory (`0700`), clears any stale socket, binds and sets mode `0600`.
    pub fn bind(config: UnixServerConfig) -> RpcResult<Self> {
        let expected_uid = current_euid()?;
        let parent = config.socket_path().parent().ok_or_else(|| RpcError::new(ErrorCode::InvalidArgument, "socket path has no parent"))?;
        verify_private_dir(parent, expected_uid, true)?;
        clear_stale_socket(config.socket_path())?;
        let listener =
            UnixListener::bind(config.socket_path()).map_err(|_| RpcError::new(ErrorCode::Internal, "failed to bind unix socket"))?;
        if let Err(err) = set_socket_mode(config.socket_path(), config.socket_mode()) {
            drop(listener);
            let _ = remove_file_if_exists(config.socket_path());
            return Err(err);
        }
        Ok(Self { listener, config, expected_uid, next_conn_id: AtomicU64::new(1) })
    }

    /// Returns the bound Unix socket path.
    pub fn socket_path(&self) -> &Path {
        self.config.socket_path()
    }

    /// Returns the effective user ID required on accepted peer connections.
    pub const fn expected_uid(&self) -> u32 {
        self.expected_uid
    }

    /// Serves `router` until `shutdown_rx` triggers, then drains the connections, unlinks the
    /// socket and returns once no request handler is left running.
    ///
    /// Only the tasks of the server are waited for. Work a handler hands to `spawn_blocking` or to
    /// a task of its own is not: `serve` may return, and the owner release what that work writes
    /// to, while it still runs. An owner of such work has to wait for it itself.
    ///
    /// A handler still running after the straggler timeout is a [`ErrorCode::Unavailable`]
    /// error. The owner must then end the process while still holding what the handler may write to.
    pub async fn serve(
        self,
        router: RpcRouter,
        mut shutdown_rx: watch::Receiver<Option<bool>>,
        hooks: Arc<dyn ConnectionHooks>,
    ) -> RpcResult<()> {
        let service = router.into_service();
        let (conn_shutdown_tx, conn_shutdown_rx) = watch::channel(false);
        // Never sent on: it closes once every HTTP/2 stream task has dropped its sender.
        let (streams_alive, mut streams_done) = mpsc::channel::<()>(1);
        let mut tasks = JoinSet::new();
        let mut refusals = Refusals::default();
        let budget = Budget::new(self.config.request_budget());

        let force = loop {
            tokio::select! {
                changed = shutdown_rx.changed() => {
                    if changed.is_err() {
                        break false;
                    }
                    if let Some(force) = *shutdown_rx.borrow() {
                        break force;
                    }
                }
                accepted = self.listener.accept() => {
                    let refused = match accepted {
                        // Dropping the stream closes it.
                        Ok(_) if !make_room(&mut tasks, MAX_CONNECTIONS).await => Refusal::ConnectionCap,
                        Ok((stream, _addr)) => match verify_peer(&stream, self.expected_uid, &self.next_conn_id) {
                            Some(meta) => {
                                let connection = Connection {
                                    service: service.clone(),
                                    meta,
                                    shutdown: conn_shutdown_rx.clone(),
                                    handshake_timeout: self.config.handshake_timeout(),
                                    hooks: Arc::clone(&hooks),
                                    streams: StreamTasks(streams_alive.clone()),
                                    budget: Arc::clone(&budget),
                                };
                                spawn_connection(connection, stream, &mut tasks);
                                continue;
                            }
                            None => Refusal::PeerUid,
                        },
                        Err(_) => {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                            Refusal::Accept
                        }
                    };
                    refusals.record(refused, Instant::now(), hooks.as_ref());
                }
                Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
            }
        };

        drop(self.listener);
        let _ = remove_file_if_exists(self.config.socket_path());
        refusals.flush(hooks.as_ref());
        let _ = conn_shutdown_tx.send(true);

        // A forced shutdown waits only for what is already answered to be written: cutting a
        // connection at once can lose the reply to the request that asked for the shutdown, and its
        // client then sees a broken pipe instead of an answer.
        let patience = if force { FORCED_FLUSH.min(self.config.drain_timeout()) } else { self.config.drain_timeout() };
        let drain = async { while tasks.join_next().await.is_some() {} };
        let _ = tokio::time::timeout(patience, drain).await;
        tasks.abort_all();
        drop(streams_alive);
        // A handler that blocks its thread holds its task past the abort: an HTTP/1.1 one the
        // connection, an HTTP/2 one the detached stream.
        let stragglers = async {
            while tasks.join_next().await.is_some() {}
            streams_done.recv().await;
        };
        tokio::time::timeout(self.config.straggler_timeout(), stragglers)
            .await
            .map_err(|_| RpcError::new(ErrorCode::Unavailable, "a request handler outlived the drain"))
    }
}

/// What a forced shutdown gives each connection to take its answers and close.
const FORCED_FLUSH: Duration = Duration::from_millis(500);

/// How long a full server waits for a connection that is ending before it refuses one.
const ROOM_GRACE: Duration = Duration::from_millis(50);

/// Whether another connection fits. Finished tasks not yet joined do not count, and under load a
/// connection its peer has closed may not have run to its end yet.
async fn make_room(tasks: &mut JoinSet<()>, cap: usize) -> bool {
    while tasks.try_join_next().is_some() {}
    if tasks.len() >= cap {
        let _ = tokio::time::timeout(ROOM_GRACE, tasks.join_next()).await;
    }
    tasks.len() < cap
}

fn verify_peer(stream: &UnixStream, expected_uid: u32, next_id: &AtomicU64) -> Option<ConnMeta> {
    let cred = stream.peer_cred().ok()?;
    if !cred_matches_uid(cred.uid(), expected_uid) {
        return None;
    }
    let id = ConnectionId(next_id.fetch_add(1, Ordering::Relaxed));
    Some(ConnMeta { id, peer: PeerCred::new(cred.uid(), cred.gid(), cred.pid()) })
}

const fn cred_matches_uid(peer_uid: u32, expected_uid: u32) -> bool {
    peer_uid == expected_uid
}

fn spawn_connection(connection: Connection, stream: UnixStream, tasks: &mut JoinSet<()>) {
    let id = connection.meta.id;
    let hooks = Arc::clone(&connection.hooks);
    hooks.accepted(id);
    let closed = OnDrop(Some(move || hooks.closed(id)));
    tasks.spawn(async move {
        let _closed = closed;
        connection::serve(connection, stream).await;
    });
}

/// Runs its closure when dropped, so a connection cut at the drain deadline releases its lease too.
struct OnDrop<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        if let Some(run) = self.0.take() {
            run();
        }
    }
}

#[cfg(test)]
#[path = "tests/server.rs"]
mod tests;
