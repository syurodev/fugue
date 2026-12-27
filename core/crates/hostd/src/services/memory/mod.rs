//! `fugue.memory.v1.MemoryService` and the ephemeral `memory` topic over `fugue-memory`, which
//! holds the rules and the stored form. Who may call what is decided in `rpc`; no request field
//! names who is calling. The agent's memory tools are in `fugue-memory` too and are served by
//! `services::sessiontools`, over the same store and events.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_memory::{
    EventSink, Limits, Memory, Opening, Parts, Previews, Scanner, WorkspaceFiles, WrittenEvent, MEMORY_EVENT, MEMORY_TOPIC,
};
use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_storage::Store;
use fugue_workspace::{Error as WorkspaceError, Kind};

use crate::config::LogLevel;
use crate::events::{Event, EventHub};
use crate::log::HostLogger;
use crate::services::workspace::{Reader, WorkspaceHost};

mod rpc;
mod wire;

pub(crate) use rpc::routes;

/// The events a subscriber that falls behind can still be sent.
const RING: usize = 256;

/// The memory of the host and the previews that wait for their apply.
pub(crate) struct MemoryHost {
    memory: Memory,
    previews: Previews,
    ids: Arc<dyn IdGenerator>,
}

impl MemoryHost {
    /// The store the tools of a session read and write.
    pub(crate) fn store(&self) -> &Memory {
        &self.memory
    }
}

#[cfg(test)]
impl MemoryHost {
    /// What the calls of this service are made with, for a test over a workspace service of its
    /// own.
    pub(crate) fn parts(&self) -> (&Memory, &Previews) {
        (&self.memory, &self.previews)
    }
}

/// The unverified entries of each workspace, for the snapshot of the topic.
type Counts = Arc<Mutex<BTreeMap<String, u64>>>;

/// Publishes each write and keeps the counts the snapshot shows.
struct Published {
    counts: Counts,
    hub: Arc<EventHub>,
    logger: Arc<HostLogger>,
}

impl EventSink for Published {
    fn written(&self, event: &WrittenEvent) {
        // The count first: a snapshot that misses it is followed by the event.
        if let Some(count) = event.unverified_count {
            let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
            match count {
                0 => counts.remove(&event.workspace_id),
                _ => counts.insert(event.workspace_id.clone(), count),
            };
        }
        let news = Event::new(MEMORY_EVENT, fugue_memory::event_payload(event)).latest_for_key(&event.entry_id);
        if let Err(error) = self.hub.publish(MEMORY_TOPIC, news) {
            self.logger.log(LogLevel::Warn, &format!("publish a memory event: {}", error.code()));
        }
    }
}

/// The workspaces as the workspace service reads them.
struct HostWorkspaces(Arc<WorkspaceHost>);

impl fugue_memory::Workspaces for HostWorkspaces {
    fn open<'a>(&'a self, workspace_id: &'a str) -> Opening<'a> {
        Box::pin(async move {
            let read = self.0.reader(workspace_id).await.map_err(|err| public(&err))?;
            let reader = read.ok_or_else(|| Error::new(Code::DeadlineExceeded, "the files of the workspace did not answer in time"))?;
            Ok(Box::new(Opened(reader)) as Box<dyn WorkspaceFiles>)
        })
    }
}

struct Opened(Reader);

impl WorkspaceFiles for Opened {
    fn name(&self) -> &str {
        self.0.name()
    }

    fn hash(&self, root_name: &str, rel_path: &str) -> Result<String, Error> {
        self.0.hash_file(root_name, rel_path).map_err(|err| public(&err))
    }
}

/// The fixed words of the Go host's `publicWorkspaceError` for what a read of a workspace can
/// refuse with; never the failure's own.
fn public(err: &WorkspaceError) -> Error {
    let message = match err.kind {
        Kind::NotFound | Kind::IdInvalid => "workspace was not found",
        Kind::ConfigInvalid | Kind::ConfigTooLarge => "workspace configuration is invalid",
        Kind::OwnershipInvalid => "workspace ownership or permissions are invalid",
        Kind::PathDenied => "workspace path is not allowed",
        Kind::RootMissing => "workspace root is missing",
        Kind::RootInvalid => "workspace root is invalid",
        _ => "workspace operation failed",
    };
    Error::new(err.kind.code(), message)
}

/// The service, with its topic registered. Called once, at start.
pub(crate) async fn open(
    store: &Arc<Store>,
    workspaces: Arc<WorkspaceHost>,
    hub: &Arc<EventHub>,
    logger: &Arc<HostLogger>,
) -> Result<Arc<MemoryHost>, Error> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let counts = Counts::default();
    let events = Published { counts: Arc::clone(&counts), hub: Arc::clone(hub), logger: Arc::clone(logger) };
    // The files of an import are waited for as long as the load of their workspace.
    let limits = Limits { file_time: workspaces.load_wait(), ..Limits::default() };
    let memory = Memory::new(Parts {
        store: Arc::clone(store),
        clock: Arc::clone(&clock),
        ids: Arc::clone(&ids),
        scanner: Arc::new(Scanner),
        workspaces: Arc::new(HostWorkspaces(workspaces)),
        events: Arc::new(events),
        limits,
    });
    // Before the service is routed, so no write can be missed between the read and the events.
    let stored = memory.unverified_counts().await.map_err(|failure| failure.error)?;
    *counts.lock().unwrap_or_else(PoisonError::into_inner) = stored;
    hub.register_ephemeral(MEMORY_TOPIC, RING, move || {
        Ok(fugue_memory::snapshot_payload(&counts.lock().unwrap_or_else(PoisonError::into_inner)))
    })?;
    Ok(Arc::new(MemoryHost { memory, previews: Previews::new(clock), ids }))
}
