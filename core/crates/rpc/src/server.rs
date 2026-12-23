//! Unix-domain-socket ConnectRPC server enforcing private permissions, peer UID auth and graceful drain.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use connectrpc::server::{ConnectionInfo, Server};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::error::{ErrorCode, RpcError, RpcResult};
use crate::fs_trust::{clear_stale_socket, current_euid, remove_file_if_exists, set_socket_mode, verify_private_dir};
use crate::peer::{ConnMeta, ConnectionId, PeerCred};
use crate::router::RpcRouter;

/// Required mode bits for the private directory containing the Host API socket.
pub const SOCKET_DIR_MODE: u32 = 0o700;

/// Required mode bits for the Host API Unix domain socket file itself.
pub const SOCKET_FILE_MODE: u32 = 0o600;

/// Maximum Unix domain socket path length in bytes (leaving room for NUL under macOS `sun_path[104]`).
pub const MAX_SOCKET_PATH_BYTES: usize = 103;

/// Default graceful drain deadline after shutdown is requested.
pub const DEFAULT_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// Validated configuration for binding a local Unix domain socket server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnixServerConfig {
    socket_path: PathBuf,
    dir_mode: u32,
    socket_mode: u32,
    drain_timeout: Duration,
}

impl UnixServerConfig {
    /// Returns the configured Unix socket path.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Returns the required socket directory mode (`0o700` by default).
    pub const fn dir_mode(&self) -> u32 {
        self.dir_mode
    }

    /// Returns the required socket file mode (`0o600` by default).
    pub const fn socket_mode(&self) -> u32 {
        self.socket_mode
    }

    /// Returns the graceful drain timeout.
    pub const fn drain_timeout(&self) -> Duration {
        self.drain_timeout
    }
}

/// Builder that validates the private directory (0700), socket (0600) and path safety contract.
#[derive(Debug, Clone)]
pub struct UnixServerBuilder {
    socket_path: Option<PathBuf>,
    dir_mode: u32,
    socket_mode: u32,
    drain_timeout: Duration,
}

impl Default for UnixServerBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl UnixServerBuilder {
    /// Creates a builder configured with the default private permission contract (`0700` / `0600`).
    pub const fn new() -> Self {
        Self { socket_path: None, dir_mode: SOCKET_DIR_MODE, socket_mode: SOCKET_FILE_MODE, drain_timeout: DEFAULT_DRAIN_TIMEOUT }
    }

    /// Sets the target Unix socket path. Must be an absolute path without `..` or NUL bytes.
    pub fn socket_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.socket_path = Some(path.into());
        self
    }

    /// Sets the required directory mode bits. Must equal [`SOCKET_DIR_MODE`] (`0700`).
    pub fn dir_mode(mut self, mode: u32) -> Self {
        self.dir_mode = mode;
        self
    }

    /// Sets the required socket file mode bits. Must equal [`SOCKET_FILE_MODE`] (`0600`).
    pub fn socket_mode(mut self, mode: u32) -> Self {
        self.socket_mode = mode;
        self
    }

    /// Sets the graceful drain timeout once shutdown is triggered.
    pub fn drain_timeout(mut self, timeout: Duration) -> Self {
        self.drain_timeout = timeout;
        self
    }

    /// Validates the builder settings and returns a [`UnixServerConfig`].
    pub fn build(self) -> RpcResult<UnixServerConfig> {
        let socket_path = self.socket_path.ok_or_else(|| RpcError::new(ErrorCode::InvalidArgument, "socket path is required"))?;
        validate_socket_path(&socket_path)?;
        if self.dir_mode != SOCKET_DIR_MODE {
            return Err(RpcError::new(ErrorCode::InvalidArgument, "socket directory mode must be 0700"));
        }
        if self.socket_mode != SOCKET_FILE_MODE {
            return Err(RpcError::new(ErrorCode::InvalidArgument, "socket file mode must be 0600"));
        }
        Ok(UnixServerConfig { socket_path, dir_mode: self.dir_mode, socket_mode: self.socket_mode, drain_timeout: self.drain_timeout })
    }
}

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

    /// Triggers shutdown. Subsequent calls are idempotent; `force = true` skips waiting for drain.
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

    /// Serves `router` until `shutdown_rx` triggers, then drains active connections and unlinks the socket.
    pub async fn serve<F>(self, router: RpcRouter, mut shutdown_rx: watch::Receiver<Option<bool>>, on_conn_closed: F) -> RpcResult<()>
    where
        F: Fn(ConnectionId) + Send + Sync + 'static,
    {
        let server = Arc::new(Server::new(router.into_inner()));
        let on_closed = Arc::new(on_conn_closed);
        let (conn_shutdown_tx, conn_shutdown_rx) = watch::channel(false);
        let mut tasks = JoinSet::new();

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
                    match accepted {
                        Ok((stream, _addr)) => {
                            if let Some(meta) = verify_peer(&stream, self.expected_uid, &self.next_conn_id) {
                                spawn_connection(
                                    Arc::clone(&server),
                                    stream,
                                    meta,
                                    conn_shutdown_rx.clone(),
                                    Arc::clone(&on_closed),
                                    &mut tasks,
                                );
                            }
                        }
                        Err(_) => {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    }
                }
                Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
            }
        };

        drop(self.listener);
        let _ = remove_file_if_exists(self.config.socket_path());
        let _ = conn_shutdown_tx.send(true);

        if force {
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        } else {
            let drain = async { while tasks.join_next().await.is_some() {} };
            if tokio::time::timeout(self.config.drain_timeout(), drain).await.is_err() {
                tasks.abort_all();
                while tasks.join_next().await.is_some() {}
            }
        }
        Ok(())
    }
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

fn spawn_connection<F>(
    server: Arc<Server>,
    stream: UnixStream,
    meta: ConnMeta,
    mut shutdown_rx: watch::Receiver<bool>,
    on_closed: Arc<F>,
    tasks: &mut JoinSet<()>,
) where
    F: Fn(ConnectionId) + Send + Sync + 'static,
{
    let mut info = ConnectionInfo::new();
    info.extensions_mut().insert(meta);
    let conn_shutdown = async move {
        if *shutdown_rx.borrow() {
            return;
        }
        let _ = shutdown_rx.changed().await;
    };
    let conn_id = meta.id;
    tasks.spawn(async move {
        let _ = server.serve_connection(stream, info, conn_shutdown).await;
        on_closed(conn_id);
    });
}

fn validate_socket_path(path: &Path) -> RpcResult<()> {
    let raw = path.as_os_str().as_encoded_bytes();
    if raw.contains(&0) {
        return Err(RpcError::new(ErrorCode::InvalidArgument, "socket path must not contain NUL bytes"));
    }
    if !path.is_absolute() {
        return Err(RpcError::new(ErrorCode::InvalidArgument, "socket path must be absolute"));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(RpcError::new(ErrorCode::InvalidArgument, "socket path must not contain parent traversal"));
    }
    if path.parent().is_none() || path.file_name().is_none() {
        return Err(RpcError::new(ErrorCode::InvalidArgument, "socket path must name a file in a parent directory"));
    }
    if raw.len() > MAX_SOCKET_PATH_BYTES {
        return Err(RpcError::new(ErrorCode::InvalidArgument, "socket path exceeds OS sun_path length limit"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_accepts_valid_private_socket() {
        let cfg = UnixServerBuilder::new().socket_path("/tmp/fugue-test/host.sock").build().unwrap();
        assert_eq!(cfg.socket_path(), Path::new("/tmp/fugue-test/host.sock"));
        assert_eq!(cfg.dir_mode(), SOCKET_DIR_MODE);
        assert_eq!(cfg.socket_mode(), SOCKET_FILE_MODE);
        assert_eq!(cfg.drain_timeout(), DEFAULT_DRAIN_TIMEOUT);
    }

    #[test]
    fn builder_rejects_missing_or_relative_path() {
        let missing = UnixServerBuilder::new().build().unwrap_err();
        assert_eq!(missing.code(), ErrorCode::InvalidArgument);

        let relative = UnixServerBuilder::new().socket_path("host.sock").build().unwrap_err();
        assert_eq!(relative.code(), ErrorCode::InvalidArgument);
    }

    #[test]
    fn builder_rejects_traversal_nul_root_and_oversized_paths() {
        let traversal = UnixServerBuilder::new().socket_path("/tmp/fugue/../etc/passwd").build().unwrap_err();
        assert_eq!(traversal.code(), ErrorCode::InvalidArgument);

        let nul = UnixServerBuilder::new().socket_path("/tmp/fugue/\0host.sock").build().unwrap_err();
        assert_eq!(nul.code(), ErrorCode::InvalidArgument);

        let root = UnixServerBuilder::new().socket_path("/").build().unwrap_err();
        assert_eq!(root.code(), ErrorCode::InvalidArgument);

        let long_path = format!("/tmp/{}.sock", "a".repeat(MAX_SOCKET_PATH_BYTES));
        let too_long = UnixServerBuilder::new().socket_path(long_path).build().unwrap_err();
        assert_eq!(too_long.code(), ErrorCode::InvalidArgument);
    }

    #[test]
    fn builder_rejects_broad_permissions() {
        let bad_dir = UnixServerBuilder::new().socket_path("/tmp/fugue-test/host.sock").dir_mode(0o755).build().unwrap_err();
        assert_eq!(bad_dir.code(), ErrorCode::InvalidArgument);

        let bad_file = UnixServerBuilder::new().socket_path("/tmp/fugue-test/host.sock").socket_mode(0o644).build().unwrap_err();
        assert_eq!(bad_file.code(), ErrorCode::InvalidArgument);
    }

    #[test]
    fn shutdown_handle_is_idempotent_and_escalates_to_force() {
        let (handle, rx) = ShutdownHandle::new();
        assert!(!handle.is_triggered());
        handle.trigger(false);
        assert!(handle.is_triggered());
        assert_eq!(*rx.borrow(), Some(false));
        handle.trigger(true);
        assert_eq!(*rx.borrow(), Some(true));
        handle.trigger(false);
        assert_eq!(*rx.borrow(), Some(true));
    }
}
