//! What the store needs from the host.

use std::future::Future;
use std::pin::Pin;

use fugue_platform::errcode::Error;

use crate::journal::Change;

/// The answer of [`RootChecker::has_root`].
pub type RootCheck<'a> = Pin<Box<dyn Future<Output = Result<bool, Error>> + Send + 'a>>;

/// Tells whether a workspace has a root of a name.
pub trait RootChecker: Send + Sync {
    /// Reads the workspace. It is never called on the database thread. The caller bounds the
    /// wait: nothing is written until it has answered.
    fn has_root<'a>(&'a self, workspace_id: &'a str, root_name: &'a str) -> RootCheck<'a>;
}

/// Takes the news of committed changes.
pub trait EventSink: Send + Sync {
    /// Called on the database thread right after the commit, so the order of the calls is the
    /// order of the writes. It must not block, and it must not call the store.
    fn changed(&self, change: &Change);
}
