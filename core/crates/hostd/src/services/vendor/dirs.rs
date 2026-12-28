//! What the session runtime asks of the workspaces: where a session starts, the roots a new one
//! can run in and the session limits of the host configuration. The workspace service answers,
//! so no file of a workspace is touched on an async worker or on the storage thread.

use std::path::PathBuf;
use std::sync::Arc;

use fugue_workspace::{Checkout, Result, Workspace};
use futures::future::BoxFuture;

/// Why the workspace service gave no answer.
#[derive(Debug)]
pub(crate) enum Unread {
    /// The files of the workspace did not answer in its time; the read may still be running.
    Late,
    Refused(fugue_workspace::Error),
}

impl From<fugue_workspace::Error> for Unread {
    fn from(err: fugue_workspace::Error) -> Self {
        Self::Refused(err)
    }
}

pub(crate) trait SessionWorkspaces: Send + Sync {
    /// The directory a session starts in and the name of its root; an empty `root` names the only
    /// one.
    fn directory(self: Arc<Self>, id: String, root: String) -> BoxFuture<'static, std::result::Result<(PathBuf, String), Unread>>;
    /// The branch and linked worktree of `dir`, a directory of the workspace `id`; both empty
    /// also when git's files do not answer soon.
    fn checkout(self: Arc<Self>, id: String, dir: PathBuf) -> BoxFuture<'static, Checkout>;
    /// The workspace as it is now.
    fn workspace(self: Arc<Self>, id: String) -> BoxFuture<'static, std::result::Result<Workspace, Unread>>;
    /// The workspace as it was last read, from memory: no file is read and nothing is waited
    /// for. `None` for one not read yet.
    fn seen(&self, id: &str) -> Option<Arc<Workspace>>;
    /// The configured limits per account and for the machine; zero or less where none is set.
    fn session_limits(self: Arc<Self>) -> BoxFuture<'static, Result<(i64, i64)>>;
}
