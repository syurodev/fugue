//! Port traits the host implements for the database module.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_storage::rusqlite::Connection as Sqlite;

use crate::model::Scope;

/// A future the host's ports answer with.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// An open SSH tunnel forward. Dropping it releases the loopback listener and its connections.
pub struct TunnelForward {
    address: SocketAddr,
    _release: Box<dyn Send + Sync>,
}

impl TunnelForward {
    pub fn new(address: SocketAddr, release: impl Send + Sync + 'static) -> Self {
        Self { address, _release: Box::new(release) }
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

/// The SSH configurations of the host, as far as a connection needs them.
pub trait SshConfigs: Send + Sync {
    /// The scope of a configuration read on the caller's open SQLite transaction, or
    /// `ssh.not_found` when `workspace_id` does not see it. `Code::FailedPrecondition` means the
    /// vault is locked, which `check_ssh` relies on to answer "vault is locked".
    fn scope(&self, conn: &Sqlite, config_id: &str, workspace_id: &str) -> Result<Scope, Error>;

    /// Opens a loopback port forwarding to `host`:`port` through `config_id`.
    fn forward<'a>(
        &'a self,
        config_id: &'a str,
        workspace_id: &'a str,
        host: &'a str,
        port: u16,
    ) -> Answer<'a, Result<TunnelForward, Error>>;
}

/// What the host does for the service.
pub trait Host: Send + Sync {
    /// The stored secrets changed: whatever masks them reads them again.
    fn secrets_changed(&self) -> Answer<'_, ()>;
    /// Secrets that are about to be held in memory only: whatever masks text learns them.
    fn secrets_held(&self, values: Vec<Secret<Vec<u8>>>) -> Answer<'_, ()>;
    /// A failure that does not fail the call. It is given no value of a connection.
    fn warn(&self, what: &'static str, code: Code);
}
