//! What the work item service reads and changes of a workspace: the workspace as this service
//! reads it, and a root added to it as `AddRoot` adds one. A refusal is the one a client of this
//! service would be told.
//!
//! Callers: `services::workitems`, which decides who may call.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_workspace::{RootSpec, Workspace};

use super::errors::public_error;
use super::work::{Table, SILENT};
use super::{WorkspaceHost, LIST_WAIT};

impl WorkspaceHost {
    /// Runs `work` alone for the workspace `id`, off the storage thread, for a caller who waits
    /// `wait`.
    async fn for_items<T: Send + 'static>(
        self: &Arc<Self>,
        id: &str,
        wait: Duration,
        work: impl FnOnce(&Self, &Table, &str) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let ran = self.try_on_workspace(id.to_owned(), wait, work).await;
        let ran = ran.map_err(|_| Error::new(Code::Internal, "workspace operation failed"))?;
        ran.unwrap_or_else(|| Err(Error::new(Code::DeadlineExceeded, SILENT)))
    }

    fn read_now(&self, table: &Table, id: &str) -> Result<Workspace, Error> {
        let workspace = self.model.get(table, id).map_err(|err| public_error(&err))?;
        self.watch.note(&workspace);
        Ok(workspace)
    }

    /// The workspace `id` as it is now.
    pub(crate) async fn loaded_now(self: &Arc<Self>, id: &str) -> Result<Workspace, Error> {
        self.for_items(id, self.wait, Self::read_now).await
    }

    /// Whether `id` has a root of this name, waiting only as long as a list does.
    pub(crate) async fn has_root(self: &Arc<Self>, id: &str, name: &str) -> Result<bool, Error> {
        let workspace = self.for_items(id, self.wait.min(LIST_WAIT), Self::read_now).await?;
        Ok(workspace.roots.iter().any(|root| root.name == name))
    }

    /// Adds a root under the configuration `expected_hash` and announces it.
    pub(crate) async fn add_item_root(self: &Arc<Self>, id: &str, expected_hash: String, root: RootSpec) -> Result<Workspace, Error> {
        let add = move |host: &Self, table: &Table, id: &str| {
            let changed = host.model.add_root(table, id, &expected_hash, &root).map_err(|err| {
                host.stored_anyway(table, "root_added");
                public_error(&err)
            })?;
            host.changed("root_added", &changed);
            Ok(changed)
        };
        self.for_items(id, self.wait, add).await
    }
}
