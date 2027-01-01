//! The link's side of what an agent asks the app to show (FUG-514): one `Watch` stream per window, the read of one
//! waiting request and the mute that says no.
//!
//! A window asks for the workspace it shows. The ask is kept while there is no connection, and each connection opens it
//! again. The host gives an event to the newest watch of a workspace and keeps nothing for a window that comes later,
//! so a replaced ask closes the old stream. A stream that ends is opened again with the pauses of the topics.
//!
//! Owner: hostlink. Callers: `worker.rs`; the store sends the commands.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::accounts::RpcFailure;
use super::agent::AgentRequest;
use super::agent_wire;
use super::client::HostClient;
use super::error::LinkError;
use super::methods::{GET_UI_REQUEST_RPC, MUTE_UI_SESSION_RPC, WATCH_UI_RPC};
use super::pb::uiactions::{GetRequestRequest, MuteUiSessionRequest, WatchRequest, WatchResponse};
use super::router::Backoff;
use super::transport::ServerStream;
use super::worker::Updates;
use super::Update;

/// A stream that held this long was healthy: the next pause starts short again.
const HEALTHY: Duration = Duration::from_secs(30);

/// `owner` is the window's token: every window hears every answer, and takes only its own.
pub enum AgentCommand {
    /// The window shows this workspace and can draw these screens. Replaces what it asked before.
    Watch { owner: u64, workspace_id: String, screens: Vec<String> },
    /// The window is gone, or shows nothing that can be asked for.
    Unwatch { owner: u64 },
    /// The request that waits under this id, of a session of this workspace (a card of an action).
    Get { owner: u64, workspace_id: String, request_id: String },
    /// The user said no: this screen and target of this session stay quiet for a while.
    Mute { session_id: String, screen: String, target: BTreeMap<String, String> },
}

pub enum AgentUpdate {
    Request {
        owner: u64,
        request: Box<AgentRequest>,
    },
    /// The answer of a `Get`. The code `not_found` says the request no longer waits.
    Got {
        owner: u64,
        request_id: String,
        result: Result<Box<AgentRequest>, RpcFailure>,
    },
}

#[derive(Clone)]
pub(crate) struct Ask {
    workspace_id: String,
    screens: Vec<String>,
}

/// What each window watches, kept across connections. Clones share it.
#[derive(Clone, Default)]
pub(crate) struct Wanted(Arc<Mutex<BTreeMap<u64, Ask>>>);

impl Wanted {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<u64, Ask>> {
        // Each change is one insert or remove, so a panic elsewhere leaves nothing half done.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where a watch comes from: the host, or a script in a test.
pub(crate) trait WatchSource: Clone + Send + Sync + 'static {
    type Events: WatchEvents;
    fn open(&self, ask: &Ask) -> impl Future<Output = Result<Self::Events, LinkError>> + Send;
}

pub(crate) trait WatchEvents: Send + 'static {
    fn next(&mut self) -> impl Future<Output = Result<Option<WatchResponse>, LinkError>> + Send;
}

impl WatchSource for HostClient {
    type Events = ServerStream<WatchResponse>;
    async fn open(&self, ask: &Ask) -> Result<Self::Events, LinkError> {
        let request = WatchRequest { workspace_id: ask.workspace_id.clone(), screens: ask.screens.clone() };
        self.stream(&WATCH_UI_RPC, &request).await
    }
}

impl WatchEvents for ServerStream<WatchResponse> {
    async fn next(&mut self) -> Result<Option<WatchResponse>, LinkError> {
        ServerStream::next(self).await
    }
}

/// A refusal that retrying cannot fix: this client may not watch, the id is bad, or the host has no such service.
fn is_final(code: &str) -> bool {
    matches!(code, "permission_denied" | "invalid_argument" | "not_found" | "unimplemented")
}

/// The request as the window takes it. A bad event is dropped whole, and the line says why without a word of it.
fn checked(event: super::pb::uiactions::UiEvent, workspace_id: &str) -> Option<Box<AgentRequest>> {
    match agent_wire::check(event, workspace_id) {
        Ok(request) => Some(Box::new(request)),
        Err(reason) => {
            eprintln!("an agent's request was dropped: {reason}");
            None
        }
    }
}

async fn watch<S: WatchSource>(source: S, owner: u64, ask: Ask, updates: Updates, lost: Arc<dyn Fn() + Send + Sync>) {
    let mut backoff = Backoff::default();
    loop {
        match source.open(&ask).await {
            Ok(mut events) => {
                let opened = Instant::now();
                loop {
                    match events.next().await {
                        Ok(Some(message)) => {
                            backoff.reset();
                            if let Some(request) = message.event.and_then(|event| checked(event, &ask.workspace_id)) {
                                updates.send(Update::Agent(AgentUpdate::Request { owner, request }));
                            }
                        }
                        Err(LinkError::Refused(err)) if is_final(&err.code) => return,
                        Ok(None) | Err(LinkError::Refused(_) | LinkError::Protocol(_)) => break,
                        Err(_) => return lost(),
                    }
                }
                if opened.elapsed() >= HEALTHY {
                    backoff.reset();
                }
            }
            Err(LinkError::Unavailable) => return lost(),
            Err(LinkError::Refused(err)) if is_final(&err.code) => return,
            Err(_) => {}
        }
        tokio::time::sleep(backoff.next_delay()).await;
    }
}

/// The watch streams of one connection. Dropping it closes them.
pub(crate) struct Watches<S: WatchSource> {
    source: S,
    updates: Updates,
    lost: Arc<dyn Fn() + Send + Sync>,
    wanted: Wanted,
    tasks: HashMap<u64, JoinHandle<()>>,
}

impl<S: WatchSource> Watches<S> {
    /// Opens every watch the windows asked for before this connection.
    pub(crate) fn new(source: S, updates: Updates, wanted: Wanted, lost: impl Fn() + Send + Sync + 'static) -> Self {
        let mut watches = Self { source, updates, lost: Arc::new(lost), wanted, tasks: HashMap::new() };
        let kept: Vec<(u64, Ask)> = watches.wanted.lock().iter().map(|(owner, ask)| (*owner, ask.clone())).collect();
        for (owner, ask) in kept {
            watches.start(owner, ask);
        }
        watches
    }

    fn start(&mut self, owner: u64, ask: Ask) {
        let task = tokio::spawn(watch(self.source.clone(), owner, ask, self.updates.clone(), self.lost.clone()));
        if let Some(old) = self.tasks.insert(owner, task) {
            old.abort();
        }
    }

    pub(crate) fn watch(&mut self, owner: u64, workspace_id: String, screens: Vec<String>) {
        let ask = Ask { workspace_id, screens };
        self.wanted.lock().insert(owner, ask.clone());
        self.start(owner, ask);
    }

    pub(crate) fn unwatch(&mut self, owner: u64) {
        self.wanted.lock().remove(&owner);
        if let Some(old) = self.tasks.remove(&owner) {
            old.abort();
        }
    }
}

impl<S: WatchSource> Drop for Watches<S> {
    fn drop(&mut self) {
        for task in self.tasks.values() {
            task.abort();
        }
    }
}

async fn get(client: &HostClient, workspace_id: &str, request_id: String) -> Result<Box<AgentRequest>, RpcFailure> {
    let response = client.unary(&GET_UI_REQUEST_RPC, &GetRequestRequest { request_id }).await?;
    // Nothing the window could open: not the same as gone, which only the host may say.
    response.event.and_then(|event| checked(event, workspace_id)).ok_or(RpcFailure { code: String::new() })
}

pub(crate) fn dispatch(client: &HostClient, updates: &Updates, watches: &mut Watches<HostClient>, command: AgentCommand) {
    match command {
        AgentCommand::Watch { owner, workspace_id, screens } => watches.watch(owner, workspace_id, screens),
        AgentCommand::Unwatch { owner } => watches.unwatch(owner),
        AgentCommand::Get { owner, workspace_id, request_id } => {
            let (client, updates) = (client.clone(), updates.clone());
            tokio::spawn(async move {
                let result = get(&client, &workspace_id, request_id.clone()).await;
                updates.send(Update::Agent(AgentUpdate::Got { owner, request_id, result }));
            });
        }
        AgentCommand::Mute { session_id, screen, target } => {
            let client = client.clone();
            tokio::spawn(async move {
                let request = MuteUiSessionRequest { session_id, screen, target: target.into_iter().collect() };
                if client.unary(&MUTE_UI_SESSION_RPC, &request).await.is_err() {
                    eprintln!("the host was not told to mute a declined request");
                }
            });
        }
    }
}

/// A command while there is no connection: a watch is kept for the next one, a read fails, and a mute has no one to
/// tell.
pub(crate) fn offline(wanted: &Wanted, updates: &Updates, command: AgentCommand) {
    match command {
        AgentCommand::Watch { owner, workspace_id, screens } => {
            wanted.lock().insert(owner, Ask { workspace_id, screens });
        }
        AgentCommand::Unwatch { owner } => {
            wanted.lock().remove(&owner);
        }
        AgentCommand::Get { owner, request_id, .. } => {
            let result = Err(RpcFailure { code: "unavailable".to_owned() });
            updates.send(Update::Agent(AgentUpdate::Got { owner, request_id, result }));
        }
        AgentCommand::Mute { .. } => {}
    }
}

#[cfg(test)]
#[path = "agent_link_tests.rs"]
mod tests;
