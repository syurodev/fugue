//! What another service of the host reads of a workspace: the workspace as this service reads it,
//! and its files within the bounds of this service.
//!
//! Callers: `services::memory`.

use std::sync::Arc;
use std::time::Duration;

use fugue_workspace::{Error, Probe, Result, Workspace, Workspaces};

use super::work::{Held, Lane};
use super::{WorkspaceHost, LIST_WAIT};

/// A workspace and one of the few file calls it may run at once, which is given back when this is
/// dropped. It reads files where it is used, so that is a blocking thread.
pub(crate) struct Reader {
    model: Arc<Workspaces>,
    workspace: Workspace,
    probe: Probe,
    _call: Held,
}

impl Reader {
    pub(crate) fn name(&self) -> &str {
        &self.workspace.name
    }

    /// The lowercase hex SHA-256 of a regular file inside a root of the workspace.
    pub(crate) fn hash_file(&self, root_name: &str, rel_path: &str) -> Result<String> {
        (self.probe)(&self.workspace.id);
        self.model.hash_file(&self.workspace, root_name, rel_path)
    }
}

impl WorkspaceHost {
    /// How long a call waits for the files of a workspace.
    pub(crate) fn load_wait(&self) -> Duration {
        self.wait.min(LIST_WAIT)
    }

    /// The workspace `id` as it is now, `None` when its files do not answer soon or all its file
    /// calls are taken. It is loaded as for a caller of this service: off the storage thread, and
    /// as a change, which [`WorkspaceHost::close`] waits for, since a load can store an edit that
    /// was made by hand.
    pub(crate) async fn reader(self: &Arc<Self>, id: &str) -> Result<Option<Reader>> {
        let loaded = self.try_load(id.to_owned()).await.map_err(|_| Error::unreached())?;
        let Some(workspace) = loaded.transpose()? else {
            return Ok(None);
        };
        let call = tokio::time::timeout(self.load_wait(), self.work.hold(id, Lane::Files)).await;
        let probe = Arc::clone(&self.probe);
        Ok(call.ok().flatten().map(|call| Reader { model: Arc::clone(&self.model), workspace, probe, _call: call }))
    }
}
