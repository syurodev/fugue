//! The workspaces as the vendor session runtime reads them.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fugue_rpc::RpcResult;
use fugue_workspace::{read_git_checkout, Checkout, Error, Records, Result, Workspace, Workspaces};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::work::{Lane, Table};
use super::WorkspaceHost;
use crate::services::vendor::{SessionWorkspaces, Unread};

/// How long a start waits for the branch and worktree of its directory.
const CHECKOUT_WAIT: Duration = Duration::from_secs(2);

/// The directory a session of the workspace starts in and the name of its root.
pub(crate) fn session_directory(model: &Workspaces, db: &impl Records, id: &str, root: &str) -> Result<(PathBuf, String)> {
    let cwd = model.session_cwd(db, id, root)?;
    if !root.is_empty() {
        return Ok((cwd, root.to_owned()));
    }
    // An empty name was accepted, so there is exactly one root.
    let name = model.get(db, id)?.roots.first().map(|root| root.name.clone()).unwrap_or_default();
    Ok((cwd, name))
}

/// The limits of the host configuration, unset ones as they are written.
pub(crate) fn session_limits(model: &Workspaces) -> Result<(i64, i64)> {
    model.global_config().map(|config| (config.host.per_account_sessions, config.host.max_sessions))
}

impl WorkspaceHost {
    /// `host.heavy_commands` and `host.heavy_slot_max_hold_seconds` of the global configuration.
    pub(crate) async fn heavy_limits(self: Arc<Self>) -> RpcResult<(i64, i64)> {
        let model = Arc::clone(&self.model);
        let read = tokio::task::spawn_blocking(move || {
            model.global_config().map(|config| (config.host.heavy_commands, config.host.heavy_slot_max_hold_seconds))
        });
        read.await.unwrap_or_else(|_| Err(Error::unreached())).map_err(super::errors::refused)
    }
}

/// What one read of a workspace came to; `None` is a caller that stopped waiting.
fn answered<T>(read: RpcResult<Option<Result<T>>>) -> std::result::Result<T, Unread> {
    match read {
        Ok(Some(done)) => Ok(done?),
        Ok(None) => Err(Unread::Late),
        Err(_) => Err(Error::unreached().into()),
    }
}

impl SessionWorkspaces for WorkspaceHost {
    fn directory(self: Arc<Self>, id: String, root: String) -> BoxFuture<'static, std::result::Result<(PathBuf, String), Unread>> {
        async move {
            let read = move |host: &Self, db: &Table, id: &str| session_directory(&host.model, db, id, &root);
            answered(self.try_on_workspace(id, self.wait, read).await)
        }
        .boxed()
    }

    fn checkout(self: Arc<Self>, id: String, dir: PathBuf) -> BoxFuture<'static, Checkout> {
        async move {
            let wait = self.wait.min(CHECKOUT_WAIT);
            // Read beside the files of the workspace: a repository that hangs holds up no change.
            let read = self.work.try_run(&id, Lane::Files, wait, move || read_git_checkout(&dir));
            read.await.ok().flatten().unwrap_or_default()
        }
        .boxed()
    }

    fn workspace(self: Arc<Self>, id: String) -> BoxFuture<'static, std::result::Result<Workspace, Unread>> {
        async move {
            let read = |host: &Self, db: &Table, id: &str| host.model.get(db, id).inspect(|found| host.watch.note(found));
            answered(self.try_on_workspace(id, self.wait, read).await)
        }
        .boxed()
    }

    fn seen(&self, id: &str) -> Option<Arc<Workspace>> {
        self.watch.seen(id)
    }

    fn session_limits(self: Arc<Self>) -> BoxFuture<'static, Result<(i64, i64)>> {
        async move {
            let model = Arc::clone(&self.model);
            tokio::task::spawn_blocking(move || session_limits(&model)).await.unwrap_or_else(|_| Err(Error::unreached()))
        }
        .boxed()
    }
}
