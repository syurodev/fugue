//! The workspaces as the vendor session runtime reads them.

use std::path::PathBuf;
use std::sync::Arc;

use fugue_workspace::{Error, Records, Result, Workspace, Workspaces};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::WorkspaceHost;
use crate::services::vendor::SessionWorkspaces;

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

impl SessionWorkspaces for WorkspaceHost {
    fn directory(self: Arc<Self>, id: String, root: String) -> BoxFuture<'static, Result<(PathBuf, String)>> {
        async move {
            let read = self.on_workspace(id, move |host, db, id| session_directory(&host.model, db, id, &root)).await;
            read.unwrap_or_else(|_| Err(Error::unreached()))
        }
        .boxed()
    }

    fn workspace(self: Arc<Self>, id: String) -> BoxFuture<'static, Result<Workspace>> {
        async move {
            let read = self.on_workspace(id, |host, db, id| host.model.get(db, id).inspect(|found| host.watch.note(found))).await;
            read.unwrap_or_else(|_| Err(Error::unreached()))
        }
        .boxed()
    }

    fn session_limits(self: Arc<Self>) -> BoxFuture<'static, Result<(i64, i64)>> {
        async move {
            let model = Arc::clone(&self.model);
            tokio::task::spawn_blocking(move || session_limits(&model)).await.unwrap_or_else(|_| Err(Error::unreached()))
        }
        .boxed()
    }
}
