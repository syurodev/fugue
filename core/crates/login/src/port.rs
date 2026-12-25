//! What a vendor adapter gives the service. Every call must end by itself or be safe to drop.

use std::future::Future;
use std::pin::Pin;

use fugue_platform::errcode::Error;
use fugue_platform::redact::Secret;
use tokio::sync::mpsc;

/// A future a trait object can return.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A running login command.
pub struct Started {
    /// What it prints on either stream, closed once both ended. The adapter bounds it.
    pub lines: mpsc::Receiver<Secret<String>>,
    /// The process. Dropping the last handle must stop its whole tree.
    pub control: std::sync::Arc<dyn LoginControl>,
}

/// The process of one login.
pub trait LoginControl: Send + Sync {
    /// Writes one pasted code line to stdin; `failed_precondition` once stdin is closed.
    fn write_code<'a>(&'a self, code: &'a Secret<String>) -> BoxFuture<'a, Result<(), Error>>;
    /// The exit code, `None` when a signal ended it. It may be asked more than once.
    fn exit(&self) -> BoxFuture<'_, Option<i32>>;
    /// Stops the whole tree.
    fn stop(&self) -> BoxFuture<'_, Result<(), Error>>;
}

/// A vendor CLI with a login command.
pub trait LoginVendor: Send + Sync {
    /// Whether the CLI reads a pasted code from its stdin.
    fn accepts_code(&self) -> bool;
    /// Whether a login that times out has to be run in the person's own terminal.
    fn needs_terminal(&self) -> bool;
    /// Starts the CLI's own login command.
    fn start(&self) -> BoxFuture<'_, Result<Started, Error>>;
    /// Runs the CLI's status command; true only when it says it is logged in. It must be bounded.
    fn logged_in(&self) -> BoxFuture<'_, bool>;
}
