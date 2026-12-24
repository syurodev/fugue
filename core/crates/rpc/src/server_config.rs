//! Validated Unix socket server configuration: path safety and the private permission contract.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::connection::HANDSHAKE_TIMEOUT;
use crate::error::{ErrorCode, RpcError, RpcResult};

/// Required mode bits for the private directory containing the Host API socket.
pub const SOCKET_DIR_MODE: u32 = 0o700;

/// Required mode bits for the Host API Unix domain socket file itself.
pub const SOCKET_FILE_MODE: u32 = 0o600;

/// Maximum Unix domain socket path length in bytes (leaving room for NUL under macOS `sun_path[104]`).
pub const MAX_SOCKET_PATH_BYTES: usize = 103;

/// Default graceful drain deadline after shutdown is requested.
pub const DEFAULT_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// How long [`crate::BoundUnixServer::serve`] waits, after the drain, for handlers still running.
pub const DEFAULT_STRAGGLER_TIMEOUT: Duration = Duration::from_secs(30);

/// Request bytes held for all connections together, past the first 2 KiB of each request: room
/// for two of the largest message of any Host API service (32 MiB + 64 KiB) at once. Counted as
/// sent: a compressed message takes many times this once decompressed and decoded.
pub const DEFAULT_REQUEST_BUDGET_BYTES: usize = 80 << 20;
const _: () = assert!(DEFAULT_REQUEST_BUDGET_BYTES >= 2 * ((32 << 20) + (64 << 10)));

/// Validated configuration for binding a local Unix domain socket server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnixServerConfig {
    socket_path: PathBuf,
    dir_mode: u32,
    socket_mode: u32,
    drain_timeout: Duration,
    handshake_timeout: Duration,
    straggler_timeout: Duration,
    request_budget: usize,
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

    /// Returns how long a connection may go without a request and a lease.
    pub const fn handshake_timeout(&self) -> Duration {
        self.handshake_timeout
    }

    /// Returns the request bytes all connections may hold together.
    pub const fn request_budget(&self) -> usize {
        self.request_budget
    }

    /// Returns how long handlers may outlive the drain before `serve` gives up on them.
    pub const fn straggler_timeout(&self) -> Duration {
        self.straggler_timeout
    }
}

/// Builder that validates the private directory (0700), socket (0600) and path safety contract.
#[derive(Debug, Clone)]
pub struct UnixServerBuilder {
    socket_path: Option<PathBuf>,
    dir_mode: u32,
    socket_mode: u32,
    drain_timeout: Duration,
    handshake_timeout: Duration,
    straggler_timeout: Duration,
    request_budget: usize,
}

impl Default for UnixServerBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl UnixServerBuilder {
    /// Creates a builder configured with the default private permission contract (`0700` / `0600`).
    pub const fn new() -> Self {
        Self {
            socket_path: None,
            dir_mode: SOCKET_DIR_MODE,
            socket_mode: SOCKET_FILE_MODE,
            drain_timeout: DEFAULT_DRAIN_TIMEOUT,
            handshake_timeout: HANDSHAKE_TIMEOUT,
            straggler_timeout: DEFAULT_STRAGGLER_TIMEOUT,
            request_budget: DEFAULT_REQUEST_BUDGET_BYTES,
        }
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

    /// Sets how long a connection may go without a request and a lease.
    pub fn handshake_timeout(mut self, timeout: Duration) -> Self {
        self.handshake_timeout = timeout;
        self
    }

    /// Sets how long handlers may outlive the drain before `serve` gives up on them.
    pub fn straggler_timeout(mut self, timeout: Duration) -> Self {
        self.straggler_timeout = timeout;
        self
    }

    /// Sets the request bytes all connections may hold together.
    pub fn request_budget(mut self, bytes: usize) -> Self {
        self.request_budget = bytes;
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
        Ok(UnixServerConfig {
            socket_path,
            dir_mode: self.dir_mode,
            socket_mode: self.socket_mode,
            drain_timeout: self.drain_timeout,
            handshake_timeout: self.handshake_timeout,
            straggler_timeout: self.straggler_timeout,
            request_budget: self.request_budget,
        })
    }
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
}
