//! The owner of the eight work item tables: what it is built from and how its work reaches the
//! database thread.

use std::sync::Arc;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_storage::rusqlite::{Connection, Transaction};
use fugue_storage::{db_error, Store};
use fugue_vault::Vault;

use crate::error::Failure;
use crate::ports::{EventSink, RootChecker};

/// What [`WorkItems::new`] is built from.
pub struct Parts {
    /// The database.
    pub store: Arc<Store>,
    /// Seals and opens the content.
    pub vault: Vault,
    /// The time of writes.
    pub clock: Arc<dyn Clock>,
    /// The identifiers of new items, links and steps.
    pub ids: Arc<dyn IdGenerator>,
    /// The roots of the workspaces.
    pub roots: Arc<dyn RootChecker>,
    /// Takes the news of writes.
    pub events: Arc<dyn EventSink>,
    /// Run once before the next answer or commit is checked against the vault, so that a test
    /// can lock it under way.
    #[cfg(test)]
    pub(crate) before_held: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// The work items. A clone is the same store.
///
/// A write runs to its end once it is queued, also when its future is dropped: the outcome of a
/// dropped call is unknown, and its news still reaches the event sink.
#[derive(Clone)]
pub struct WorkItems {
    pub(crate) parts: Arc<Parts>,
}

impl WorkItems {
    /// Work items over `parts`.
    pub fn new(parts: Parts) -> Self {
        Self { parts: Arc::new(parts) }
    }

    /// Runs `work` on the database thread. A transaction it leaves open is rolled back.
    pub(crate) async fn db<T, F>(&self, work: F) -> Result<T, Failure>
    where
        T: Send + 'static,
        F: FnOnce(&Parts, &mut Connection) -> Result<T, Failure> + Send + 'static,
    {
        let parts = Arc::clone(&self.parts);
        self.parts.store.call(move |conn| Ok(work(&parts, conn))).await?
    }
}

impl Parts {
    pub(crate) fn new_id(&self, what: &'static str) -> Result<String, Failure> {
        self.ids.new_id().map_err(|err| Error::wrap(Code::Internal, what, err).into())
    }
}

pub(crate) fn commit(tx: Transaction<'_>) -> Result<(), Error> {
    tx.commit().map_err(|err| db_error("commit work item change", err))
}
