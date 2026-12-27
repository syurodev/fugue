//! The owner of the two memory tables: what it is built from and how its work reaches the
//! database thread and the blocking threads.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_storage::rusqlite::Connection;
use fugue_storage::Store;

use crate::error::{invalid, Failure};
use crate::freshness::Files;
use crate::guarded::CommitGate;
use crate::masked::Mask;
use crate::ports::{EventSink, SecretScanner, Workspaces};
use crate::previews::PREVIEW_BYTES;
use crate::refusals::Refusals;
use crate::search::MaskedIndexes;
use crate::text;
use crate::time::Time;

/// The limits a test may lower.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Writes of one agent session in an hour.
    pub writes_per_session_hour: u64,
    /// Valid entries of one workspace.
    pub valid_entries_per_workspace: u64,
    /// How long one search may hold the database.
    pub search_time: Duration,
    /// How many entries no longer valid a masked search looks at, the last written first.
    pub old_entries_searched: usize,
    /// How long an import preview waits for the anchored files of its workspace.
    pub file_time: Duration,
    /// The bytes one import preview may hold.
    pub preview_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            writes_per_session_hour: 60,
            valid_entries_per_workspace: 2_000,
            search_time: Duration::from_secs(2),
            old_entries_searched: 1_000,
            file_time: Duration::from_secs(5),
            preview_bytes: PREVIEW_BYTES,
        }
    }
}

/// What [`Memory::new`] is built from.
pub struct Parts {
    /// The database.
    pub store: Arc<Store>,
    /// The time of writes.
    pub clock: Arc<dyn Clock>,
    /// The identifiers of new entries.
    pub ids: Arc<dyn IdGenerator>,
    /// The secret scanner.
    pub scanner: Arc<dyn SecretScanner>,
    /// The workspaces.
    pub workspaces: Arc<dyn Workspaces>,
    /// Takes the news of writes.
    pub events: Arc<dyn EventSink>,
    /// The limits.
    pub limits: Limits,
}

/// Workspace memory. A clone is the same memory.
#[derive(Clone)]
pub struct Memory {
    pub(crate) parts: Arc<Parts>,
    /// Shared by every clone.
    pub(crate) refused: Arc<Refusals>,
    /// Commits the writes; `None` commits each as it is.
    pub(crate) commit: Option<CommitGate>,
    /// Masks what is read for a model; `None` reads the entries as they are.
    pub(crate) mask: Option<Mask>,
    /// The indexes of masked searches, shared by every clone.
    pub(crate) indexes: MaskedIndexes,
    /// Set for one read: how often `indexes` had been dropped when it was let in.
    pub(crate) admitted: Option<u64>,
}

impl Memory {
    /// Memory over `parts`.
    pub fn new(parts: Parts) -> Self {
        Self {
            parts: Arc::new(parts),
            refused: Arc::default(),
            commit: None,
            mask: None,
            indexes: MaskedIndexes::default(),
            admitted: None,
        }
    }

    pub(crate) fn now(&self) -> Time {
        Time::from_system(self.parts.clock.now())
    }

    pub(crate) fn new_id(&self) -> Result<String, Failure> {
        self.parts.ids.new_id().map_err(|err| Error::wrap(Code::Internal, "generate workspace memory entry ID", err).into())
    }

    /// Runs `work` on the database thread. What it refuses with rolls back its transaction.
    pub(crate) async fn db<T, F>(&self, work: F) -> Result<T, Failure>
    where
        T: Send + 'static,
        F: FnOnce(&Memory, &mut Connection) -> Result<T, Failure> + Send + 'static,
    {
        let memory = self.clone();
        self.parts.store.call(move |conn| Ok(work(&memory, conn))).await?
    }

    /// Reads one workspace; the reading of its anchored files happens later, on a blocking thread.
    /// Not for the database thread.
    pub(crate) async fn open(&self, workspace_id: &str) -> Files {
        Files::new(self.parts.workspaces.open(workspace_id).await)
    }

    /// [`Memory::open`] for what is about to be shown. With nothing anchored the workspace is left
    /// alone: no file would be read, and opening it can wait for its file calls.
    pub(crate) async fn open_if(&self, anchored: bool, workspace_id: &str) -> Files {
        match anchored {
            true => self.open(workspace_id).await,
            false => Files::unopened(),
        }
    }
}

/// Runs work that reads files or takes long on a blocking thread.
pub(crate) async fn blocking<T, F>(work: F) -> Result<T, Failure>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(work).await.map_err(|err| Error::wrap(Code::Internal, "workspace memory task", err).into())
}

pub(crate) fn require(values: &[&str], message: &str) -> Result<(), Failure> {
    if values.iter().any(|value| text::blank(value)) {
        return Err(invalid(message));
    }
    Ok(())
}
