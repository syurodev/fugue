//! What workspace memory needs from the host.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::Connection;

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

/// The workspaces the host knows.
pub trait Workspaces: Send + Sync {
    /// Reads the record of one workspace. It runs on the database thread.
    fn open(&self, conn: &Connection, workspace_id: &str) -> Result<Box<dyn WorkspaceFiles>, Error>;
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
