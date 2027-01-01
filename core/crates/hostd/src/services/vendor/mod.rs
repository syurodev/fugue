//! The vendor session runtime: the port of the vendor session part of `internal/app` for what a
//! Claude session uses. Each running session has one actor, the only writer of its journal; a
//! stop never waits behind it. What the vendor writes is untrusted data: it reaches clients only
//! through the transcript service and never a log.
//!
//! Served: the probe, the model and command lists, start, send, steer, interrupt, close, resume, list, the session tree, the
//! `vendor-sessions` topic, the live controls, the composer's reads, and a vendor's permission
//! requests and questions, taken to the user through `services::interaction`. The changes of a turn
//! are taken by `services::snapshots`.

mod account;
mod activity;
mod actor;
mod boot;
mod change;
mod closing;
mod command;
mod compaction;
mod composer;
mod controls;
mod decided;
mod deliver;
mod dirs;
mod drain;
mod fail;
mod failure;
mod finish;
mod group;
mod journal;
mod keyed;
mod line;
mod live;
mod lost;
mod models;
mod observe;
mod ops;
mod own;
mod owners;
mod ports;
mod preparing;
mod recover;
mod rpc;
mod rpc_controls;
mod rpc_listing;
mod send_now;
mod sent;
mod slots;
mod start;
mod steer;
mod topic;
mod tree;
mod view;
mod viewing;
mod waiting;

/// `text` as `mask` leaves it, or nothing when the vault was not unlocked all along: under a lock
/// the mask has no values, also under one that ended before the text was out.
pub(crate) async fn released_through(vault: &Vault, mask: &dyn Masker, text: &str) -> String {
    let before = vault.snapshot();
    if text.is_empty() || before.state != VaultState::Unlocked || mask.ready().await.is_err() {
        return String::new();
    }
    let masked = mask.redact(text).into_owned();
    // Every lock and unlock raises the revision.
    match vault.snapshot() == before {
        true => masked,
        false => String::new(),
    }
}

#[cfg(test)]
#[path = "../../tests/vendor/mod.rs"]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Error;
use fugue_platform::ids::{IdGenerator, OsRandom};
use fugue_process::ProcessHost;
use fugue_vault::{State as VaultState, Vault};
use fugue_vendor_contract::{Accounts, Adapter, CloseReason, ImageLimits, PeerOwner};
use fugue_vendorstore::Session as Record;

pub(crate) use account::{AccountSettings, Configured, Homes};
pub(crate) use boot::{open, Host, STOP_LIMIT};
pub(crate) use dirs::{SessionWorkspaces, Unread};
pub(crate) use ports::{AnswerGate, Asking, Decided, RequestRelay, TurnSnapshots};
#[cfg(test)]
pub(crate) use ports::{NoSnapshots, RefuseAll};
pub(crate) use rpc::routes;
pub(crate) use sent::FOLDER_TYPE;
pub(crate) use start::ROLE as USER_SESSION_ROLE;
pub(crate) use tree::{pull_state_wire, PendingRequests};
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

use super::sessiontools::{Bridge, SessionBinding, SessionTokens};
use super::transcript::{Masker, Transcripts};
use crate::config::LogLevel;
use crate::events::EventHub;
use crate::log::HostLogger;

/// What is told that a session ended.
pub(crate) type EndHook = Box<dyn Fn(&str) + Send + Sync>;

/// What the runtime is built from.
pub(super) struct Ports {
    pub(crate) vault: Vault,
    pub(crate) transcripts: Arc<Transcripts>,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) logger: Arc<HostLogger>,
    pub(crate) adapter: Arc<dyn Adapter>,
    pub(crate) workspaces: Arc<dyn SessionWorkspaces>,
    pub(crate) ids: Arc<dyn IdGenerator>,
    pub(crate) snapshots: Arc<dyn TurnSnapshots>,
    pub(crate) relay: Arc<dyn RequestRelay>,
    /// Told what a session learns about its account.
    pub(crate) accounts: Arc<Accounts>,
    /// What the accounts are made from.
    pub(crate) homes: Homes,
    /// Every vendor process of the host, the logins' and checks' included.
    pub(crate) processes: ProcessHost,
    /// How a session reaches Fugue's tools; without it, it is given no token.
    pub(crate) bridge: Option<Bridge>,
    /// The hook of the crash recovery tests.
    pub(crate) crash_point: Option<String>,
}

#[derive(Default)]
struct Registry {
    closed: bool,
    live: HashMap<String, Arc<Live>>,
    /// Starts and resumes that hold a slot of the session cap, with their account.
    reserved: HashMap<String, slots::Account>,
    /// The resumes under way, which a close has to be told of: see `closing.rs`.
    resuming: HashMap<String, closing::Asked>,
    /// What is in doubt about the process of a refused resume: see `recover.rs`.
    refused: HashMap<String, Doubt>,
}

pub(crate) struct VendorSessions {
    vault: Vault,
    transcripts: Arc<Transcripts>,
    logger: Arc<HostLogger>,
    adapter: Arc<dyn Adapter>,
    workspaces: Arc<dyn SessionWorkspaces>,
    ids: Arc<dyn IdGenerator>,
    snapshots: Arc<dyn TurnSnapshots>,
    relay: Arc<dyn RequestRelay>,
    accounts: Arc<Accounts>,
    homes: Homes,
    processes: ProcessHost,
    bridge: Option<Bridge>,
    tokens: Arc<SessionTokens>,
    crash_point: Option<String>,
    registry: Mutex<Registry>,
    /// One slot is counted and reserved at a time.
    reserving: tokio::sync::Mutex<()>,
    doubts: Mutex<HashMap<String, Doubt>>,
    owners: Arc<Owners>,
    commands: Commands<Done>,
    activity: Arc<Activities>,
    listings: Listings,
    /// The messages whose images are being scaled down.
    preparing: preparing::Preparing,
    /// The command lists a draft pane shows before it has a session.
    seen: composer::Seen,
    rereads: tree::Rereads,
    topic: OnceLock<Arc<SessionsTopic>>,
    /// Told of each session that ended, once its token is gone. Set by the router, for what other
    /// services keep for a session.
    pub(crate) on_end: OnceLock<EndHook>,
}

impl VendorSessions {
    /// Detaches what the previous host left, ends its processes and registers the topic. It runs
    /// before the host serves anyone.
    pub(super) async fn open(ports: Ports) -> Result<Arc<Self>, Error> {
        let Ports {
            vault,
            transcripts,
            hub,
            logger,
            adapter,
            workspaces,
            ids,
            snapshots,
            relay,
            accounts,
            homes,
            processes,
            bridge,
            crash_point,
        } = ports;
        let service = Arc::new(Self {
            vault,
            transcripts,
            logger: Arc::clone(&logger),
            adapter,
            workspaces,
            ids,
            snapshots,
            relay,
            accounts,
            homes,
            processes,
            bridge,
            tokens: SessionTokens::new(Arc::new(OsRandom)),
            crash_point,
            registry: Mutex::default(),
            reserving: tokio::sync::Mutex::default(),
            doubts: Mutex::default(),
            owners: Owners::new(),
            commands: Commands::new(),
            activity: Arc::default(),
            listings: Listings::default(),
            preparing: Default::default(),
            seen: composer::Seen::default(),
            rereads: tree::Rereads::default(),
            topic: OnceLock::new(),
            on_end: OnceLock::new(),
        });
        service.recover().await?;
        // So that the extra accounts are listed from the start. A use of one reads them again.
        if service.sync_accounts().await.is_err() {
            service.log(LogLevel::Warn, "the configured vendor accounts could not be read");
        }
        let transcripts = Arc::clone(&service.transcripts);
        let topic = SessionsTopic::register(hub, transcripts, logger, Arc::downgrade(&service)).await?;
        service.activity.bind(Arc::clone(&topic));
        let _ = service.topic.set(topic);
        Ok(service)
    }

    /// Stops every session, also one still starting, and waits up to `limit` for the processes
    /// to end and the sessions to be recorded. Nothing starts afterwards. Calls may overlap.
    pub(crate) async fn close(&self, limit: Duration) {
        // Closed before the tokens go: an install tells a stopping host from a close of the user.
        let sessions: Vec<Arc<Live>> = {
            let mut registry = self.registry();
            registry.closed = true;
            registry.live.values().cloned().collect()
        };
        // Before the sessions stop: no token and no request outlives them, nothing new is asked.
        self.tokens.revoke_all();
        self.relay.shutdown();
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

    /// Tells the clients that the pull requests of `session` changed (FUG-685).
    pub(crate) fn pulls_changed(&self, session: &str) {
        self.activity.pulls_changed(session);
    }

    /// Whether `pid` belongs to a vendor's process tree, from the spawn on, as far as the host can
    /// tell (see the limit in `docs/ports.md`): the Host API refuses it as a client. An error is a
    /// refusal too. The sessions are asked, then every other tree of
    /// the host: a login, a check and the version probe before a start.
    pub(crate) async fn owns_peer(&self, pid: i32) -> Result<bool, Error> {
        let live = || -> Vec<Arc<dyn PeerOwner>> { self.registry().live.values().map(|live| live.session.peer_owner()).collect() };
        if self.owners.owns(pid, live).await? {
            return Ok(true);
        }
        let processes = self.processes.clone();
        self.owners.scan(move || processes.owns_pid(pid)).await
    }

    /// The tokens of the running sessions, which the session tool service takes back.
    pub(crate) fn tokens(&self) -> &Arc<SessionTokens> {
        &self.tokens
    }

    /// Whether `pid` belongs to the process tree of `session`, its spawn under way included. An
    /// ended session has none. An error is a refusal.
    pub(crate) async fn session_owns_peer(&self, session: &str, pid: i32) -> Result<bool, Error> {
        let live = || self.live(session).map(|live| live.session.peer_owner());
        self.owners.session_owns(session, pid, live).await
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

    /// Text the vendor or a client wrote, as it may leave the host: masked, and empty unless the
    /// vault stayed unlocked and the values to mask with could be read.
    async fn released(&self, text: &str) -> String {
        released_through(&self.vault, self.transcripts.mask().as_ref(), text).await
    }

    async fn publish_changes(&self) {
        if let Some(topic) = self.topic.get() {
            topic.notify().await;
        }
    }

    /// Whether the run the binding was minted for is the installed, live one of its session: not
    /// one still starting, refused or followed by another.
    pub(crate) fn runs(&self, binding: &SessionBinding) -> bool {
        self.live(&binding.session_id).is_some_and(|live| live.minted(binding))
    }

    /// What the adapter's models keep of an image.
    pub(crate) fn image_limits(&self) -> Option<ImageLimits> {
        self.adapter.capability().images
    }

    /// The turn `session` is in, also one the vendor began by itself; empty when there is none.
    pub(crate) fn current_turn(&self, session: &str) -> String {
        let Some(live) = self.live(session) else { return String::new() };
        let gate = live.gate();
        gate.turn.clone().or_else(|| gate.own.clone()).unwrap_or_default()
    }

    /// Why the session cannot be resumed; empty when it can.
    fn resume_block(&self, info: &Record) -> &'static str {
        if info.resume_handle.is_empty() {
            "no_handle"
        } else if info.vendor != start::CLAUDE {
            "vendor_cannot"
        } else if self.stop_state(info) == StopState::Unproved {
            "stop_unproved"
        } else {
            ""
        }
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
