//! What workspace memory needs from the host.

use std::future::Future;
use std::pin::Pin;

use fugue_platform::errcode::Error;

use crate::entry::WrittenEvent;

/// Finds secrets in text before it is kept or shown.
pub trait SecretScanner: Send + Sync {
    /// The kinds of the secrets in `text`, in the order they appear. Never the secrets.
    fn kinds(&self, text: &str) -> Vec<String>;
}

/// The token shapes and assignments of `fugue-secrets`, as the Go host scans an entry. It does not
/// need the vault, so a locked vault changes nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scanner;

impl SecretScanner for Scanner {
    fn kinds(&self, text: &str) -> Vec<String> {
        fugue_secrets::find(text).iter().map(|finding| finding.kind.as_str().to_owned()).collect()
    }
}

/// The read of one workspace.
pub type Opening<'a> = Pin<Box<dyn Future<Output = Result<Box<dyn WorkspaceFiles>, Error>> + Send + 'a>>;

/// The workspaces the host knows.
pub trait Workspaces: Send + Sync {
    /// Reads one workspace. That reads its configuration files, so it is never called on the
    /// database thread.
    fn open<'a>(&'a self, workspace_id: &'a str) -> Opening<'a>;
}

/// One workspace.
pub trait WorkspaceFiles: Send {
    /// The name of the workspace.
    fn name(&self) -> &str;

    /// The lowercase hex SHA-256 of a regular file inside a root of the workspace. It reads the
    /// file, so it never runs on the database thread or on a thread of the async runtime.
    fn hash(&self, root_name: &str, rel_path: &str) -> Result<String, Error>;
}

/// Takes the news of committed writes.
pub trait EventSink: Send + Sync {
    /// Called on the database thread right after the commit, so the order of the calls is the
    /// order of the writes. It must not block.
    fn written(&self, event: &WrittenEvent);
}
