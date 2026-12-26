//! The vendor session runtime: the port of the vendor session part of `internal/app` for what a
//! Claude session uses. Each running session has one actor, the only writer of its journal; a
//! stop never waits behind it. What the vendor writes is untrusted data: it reaches clients only
//! through the transcript service and never a log.
//!
//! Served: the probe, start, send, steer, interrupt, close, resume, list, the `vendor-sessions`
//! topic, the live controls, and a vendor's permission requests and questions, taken to the user
//! through `services::interaction`. The changes of a turn are taken by `services::snapshots`. The
//! composer is not served: its methods answer `unimplemented`.

mod activity;
mod actor;
mod boot;
mod change;
mod command;
mod controls;
mod decided;
mod deliver;
mod failure;
mod finish;
mod journal;
mod line;
mod live;
mod models;
mod observe;
mod ops;
mod owners;
mod ports;
mod recover;
mod rpc;
mod rpc_controls;
mod slots;
mod start;
mod steer;
mod topic;
mod view;

#[cfg(test)]
#[path = "../../tests/vendor/mod.rs"]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Error;
use fugue_platform::ids::IdGenerator;
use fugue_process::ProcessHost;
use fugue_storage::Store;
use fugue_vault::{State as VaultState, Vault};
use fugue_vendor_contract::{Accounts, Adapter, CloseReason, PeerOwner};
use fugue_vendorstore::Session as Record;
use fugue_workspace::Workspaces;

pub(crate) use boot::{open, Host, STOP_LIMIT};
pub(crate) use ports::{AnswerGate, Asking, Decided, RequestRelay, TurnSnapshots};
#[cfg(test)]
pub(crate) use ports::{NoSnapshots, RefuseAll};
pub(crate) use rpc::routes;
pub(crate) use view::go_json;

use activity::Activities;
use command::Commands;
use failure::{public, Failed};
use live::Live;
use models::Listings;
use ops::Done;
use owners::Owners;
use recover::{Doubt, StopState};
use topic::SessionsTopic;
use view::View;

use super::transcript::Transcripts;
use crate::config::LogLevel;
use crate::events::EventHub;
use crate::log::HostLogger;

/// What the runtime is built from.
pub(super) struct Ports {
    pub(crate) store: Arc<Store>,
    pub(crate) vault: Vault,
    pub(crate) transcripts: Arc<Transcripts>,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) logger: Arc<HostLogger>,
    pub(crate) adapter: Arc<dyn Adapter>,
    pub(crate) workspaces: Arc<Workspaces>,
    pub(crate) ids: Arc<dyn IdGenerator>,
    pub(crate) snapshots: Arc<dyn TurnSnapshots>,
    pub(crate) relay: Arc<dyn RequestRelay>,
    /// Told what a session learns about its account.
    pub(crate) accounts: Arc<Accounts>,
    /// Every vendor process of the host, the logins' and checks' included.
    pub(crate) processes: ProcessHost,
    /// The hook of the crash recovery tests.
    pub(crate) crash_point: Option<String>,
}

#[derive(Default)]
struct Registry {
    closed: bool,
    live: HashMap<String, Arc<Live>>,
    /// Starts and resumes that hold a slot of the session cap, with their account.
    reserved: HashMap<String, slots::Account>,
}

pub(crate) struct VendorSessions {
    store: Arc<Store>,
    vault: Vault,
    transcripts: Arc<Transcripts>,
    logger: Arc<HostLogger>,
    adapter: Arc<dyn Adapter>,
    workspaces: Arc<Workspaces>,
    ids: Arc<dyn IdGenerator>,
    snapshots: Arc<dyn TurnSnapshots>,
    relay: Arc<dyn RequestRelay>,
    accounts: Arc<Accounts>,
    processes: ProcessHost,
    crash_point: Option<String>,
    registry: Mutex<Registry>,
    /// One slot is counted and reserved at a time.
    reserving: tokio::sync::Mutex<()>,
    doubts: Mutex<HashMap<String, Doubt>>,
    owners: Arc<Owners>,
    commands: Commands<Done>,
    activity: Arc<Activities>,
    listings: Listings,
    topic: OnceLock<Arc<SessionsTopic>>,
}

impl VendorSessions {
    /// Detaches what the previous host left, ends its processes and registers the topic. It runs
    /// before the host serves anyone.
    pub(super) async fn open(ports: Ports) -> Result<Arc<Self>, Error> {
        let Ports { store, vault, transcripts, hub, logger, adapter, workspaces, ids, snapshots, relay, accounts, processes, crash_point } =
            ports;
        let service = Arc::new(Self {
            store,
            vault,
            transcripts,
            logger: Arc::clone(&logger),
            adapter,
            workspaces,
            ids,
            snapshots,
            relay,
            accounts,
            processes,
            crash_point,
            registry: Mutex::default(),
            reserving: tokio::sync::Mutex::default(),
            doubts: Mutex::default(),
            owners: Owners::new(),
            commands: Commands::new(),
            activity: Arc::default(),
            listings: Listings::default(),
            topic: OnceLock::new(),
        });
        service.recover().await?;
        let transcripts = Arc::clone(&service.transcripts);
        let topic = SessionsTopic::register(hub, transcripts, logger, Arc::downgrade(&service)).await?;
        service.activity.bind(Arc::clone(&topic));
        let _ = service.topic.set(topic);
        Ok(service)
    }

    /// Stops every session, also one still starting, and waits up to `limit` for the processes
    /// to end and the sessions to be recorded. Nothing starts afterwards. Calls may overlap.
    pub(crate) async fn close(&self, limit: Duration) {
        // Before the sessions stop: no request outlives them and nothing new is asked.
        self.relay.shutdown();
        let sessions: Vec<Arc<Live>> = {
            let mut registry = self.registry();
            registry.closed = true;
            registry.live.values().cloned().collect()
        };
        for live in &sessions {
            live.request_close(CloseReason::HostStop);
        }
        let all = async {
            // The adapter knows every process it spawned, also those no session holds yet.
            self.adapter.shutdown(boot::KILL_AFTER).await;
            for live in &sessions {
                live.wait().await;
            }
        };
        if tokio::time::timeout(limit, all).await.is_err() {
            self.log(LogLevel::Warn, "some vendor sessions did not stop in time");
        }
    }

    /// Whether `pid` belongs to a vendor's process tree, from the spawn on, as far as the host can
    /// tell (see the limit in `docs/ports.md`): the Host API refuses it as a client. An error is a
    /// refusal too. The sessions are asked, then every other tree of
    /// the host: a login, a check and the version probe before a start.
    pub(crate) async fn owns_peer(&self, pid: i32) -> Result<bool, Error> {
        let live = || -> Vec<Arc<dyn PeerOwner>> { self.registry().live.values().map(|live| live.session.peer_owner()).collect() };
        Ok(self.owners.owns(pid, live).await? || self.processes.owns_pid(pid)?)
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn doubts(&self) -> MutexGuard<'_, HashMap<String, Doubt>> {
        self.doubts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn live(&self, session: &str) -> Option<Arc<Live>> {
        self.registry().live.get(session).cloned()
    }

    fn release(&self, live: &Arc<Live>) {
        let mut registry = self.registry();
        if registry.live.get(&live.session_id).is_some_and(|held| Arc::ptr_eq(held, live)) {
            registry.live.remove(&live.session_id);
        }
    }

    fn log(&self, level: LogLevel, message: &str) {
        self.logger.log(level, message);
    }

    fn unlocked(&self) -> bool {
        self.vault.snapshot().state == VaultState::Unlocked
    }

    async fn publish_changes(&self) {
        if let Some(topic) = self.topic.get() {
            topic.notify().await;
        }
    }

    /// A stored session with what the host knows about it now.
    async fn listed(&self, info: &Record) -> View {
        let mut view = View::of(info);
        // Masked like every text that leaves the host: a value may be protected after the title
        // was stored. Without the protected values there is no title.
        if let Some(title) = self.transcripts.records().session_title(info).await {
            if self.transcripts.mask().ready().await.is_ok() {
                view.title = self.transcripts.redact(title.reveal());
            }
        }
        let block = if info.resume_handle.is_empty() {
            "no_handle"
        } else if info.vendor != start::CLAUDE {
            "vendor_cannot"
        } else if self.stop_state(info) == StopState::Unproved {
            "stop_unproved"
        } else {
            ""
        };
        view.resumable = block.is_empty();
        if start::stopped(&info.state) {
            view.resume_block = block;
        }
        let activity = self.activity.get(&info.id);
        view.activity = activity.name;
        view.activity_thinking_tokens = activity.thinking_tokens;
        view.subagent_parent_item_id = activity.subagent_parent_item_id;
        view.subagent_events = activity.subagent_events;
        view.background_agents = activity.background_agents;
        view
    }

    /// The view an RPC answers with.
    async fn enriched(&self, info: &Record) -> View {
        let mut view = self.listed(info).await;
        if start::stopped(&info.state) {
            let outcome = self.transcripts.records().last_turn_outcome(&info.id).await;
            view.last_turn_unknown = outcome.is_ok_and(|outcome| outcome == "unknown");
        }
        view
    }

    async fn view(&self, session: &str) -> Result<View, Failed> {
        let info = self.transcripts.records().snapshot(session).await.map_err(|err| public(&err))?;
        Ok(self.enriched(&info).await)
    }

    /// Every session and the sequence of the `vendor-sessions` topic the list reflects.
    async fn list(&self) -> Result<(Vec<View>, i64), Failed> {
        let (records, last) = self.transcripts.records().session_list().await.map_err(|err| public(&err))?;
        let mut views = Vec::with_capacity(records.len());
        for record in &records {
            views.push(self.enriched(record).await);
        }
        Ok((views, last))
    }
}
