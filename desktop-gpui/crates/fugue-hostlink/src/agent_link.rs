//! The link's side of what an agent asks the app to show (FUG-514): one `Watch` stream per window, the read of one
//! waiting request and the mute that says no.
//!
//! A window asks for the workspace it shows. A watch lives as long as its connection: the next connection opens none
//! by itself, because the app asks again once it has read the vault, and an event before that would be said as
//! delivered and dropped. The host gives an event to the newest watch of a workspace and keeps nothing for a window
//! that comes later, so a replaced ask closes the old stream. A stream that ends is opened again with the pauses of the
//! topics. A no the host could not be told is tried again, on this connection and then on the next, for as long as the
//! host would have kept it.
//!
//! Owner: hostlink. Callers: `worker.rs`; the store sends the commands.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::convert::Infallible;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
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
/// How long the host keeps a session quiet after a no, and so how long a no is worth telling.
const MUTE_LASTS: Duration = Duration::from_secs(600);
/// The most noes kept; past it the oldest goes.
const MAX_NOES: usize = 32;

/// Which state of the vault the app was in: the host's incarnation and the revision of its status.
pub type VaultEpoch = (String, u64);

/// `owner` is the window's token: every window hears every answer, and takes only its own.
pub enum AgentCommand {
    /// The window shows this workspace and can draw these screens. Replaces what it asked before.
    Watch { owner: u64, workspace_id: String, screens: Vec<String> },
    /// The window is gone, or shows nothing that can be asked for.
    Unwatch { owner: u64 },
    /// The request that waits under this id, of a session of this workspace (a card of an action). `asked_in` comes back
    /// with the answer as it was given.
    Get { owner: u64, workspace_id: String, request_id: String, asked_in: VaultEpoch },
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
        asked_in: VaultEpoch,
        result: Result<Box<AgentRequest>, RpcFailure>,
    },
}

pub(crate) struct Ask {
    workspace_id: String,
    screens: Vec<String>,
}

struct No {
    key: u64,
    at: Instant,
    request: MuteUiSessionRequest,
}

#[derive(Default)]
struct Held {
    next: u64,
    /// Oldest first.
    noes: VecDeque<No>,
}

/// The noes the host has not answered, kept across connections. Clones share it.
#[derive(Clone, Default)]
pub(crate) struct Noes {
    held: Arc<Mutex<Held>>,
    /// Woken by each no added.
    added: Arc<Notify>,
}

impl Noes {
    fn lock(&self) -> MutexGuard<'_, Held> {
        // Each change is one push or remove, so a panic elsewhere leaves nothing half done.
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, request: MuteUiSessionRequest) {
        let mut held = self.lock();
        held.next += 1;
        let key = held.next;
        if held.noes.len() == MAX_NOES {
            held.noes.pop_front();
        }
        held.noes.push_back(No { key, at: Instant::now(), request });
        self.added.notify_one();
    }

    fn done(&self, key: u64) {
        self.lock().noes.retain(|no| no.key != key);
    }

    /// Those still worth telling, the others being dropped, and the number of the newest ever added.
    fn due(&self) -> (u64, Vec<(u64, MuteUiSessionRequest)>) {
        let mut held = self.lock();
        held.noes.retain(|no| no.at.elapsed() < MUTE_LASTS);
        (held.next, held.noes.iter().map(|no| (no.key, no.request.clone())).collect())
    }

    /// Returns once a no was added after the one numbered `seen`.
    async fn added_after(&self, seen: u64) {
        // A wake may be left over from a no that was read already; one added after this look leaves its own.
        while self.lock().next <= seen {
            self.added.notified().await;
        }
    }
}

/// Who is told a no: the host, or a script in a test.
pub(crate) trait MuteSink: Send + Sync {
    fn mute(&self, request: MuteUiSessionRequest) -> impl Future<Output = Result<(), LinkError>> + Send;
}

impl MuteSink for HostClient {
    async fn mute(&self, request: MuteUiSessionRequest) -> Result<(), LinkError> {
        self.unary(&MUTE_UI_SESSION_RPC, &request).await.map(drop)
    }
}

/// The code of a failure that no retry can fix: judged by the Connect code, not by the public code in its detail.
fn lost_cause(error: &LinkError) -> Option<&str> {
    match error {
        LinkError::Refused(host) if is_final(&host.code) => Some(&host.code),
        LinkError::NotAllowed(_) | LinkError::RequestTooLarge(_) => Some("not sent"),
        _ => None,
    }
}

/// Tells the noes of one connection, the kept ones first. One that failed in passing (no answer in time, a host that is
/// busy or in trouble) is tried again after the watch's pauses, until it is heard or too old to matter. It never ends:
/// it stops by being dropped with its connection, and while there is no no it only waits for one.
pub(crate) async fn tell<M: MuteSink>(host: M, noes: Noes) -> Infallible {
    let mut backoff = Backoff::default();
    loop {
        let mut again = false;
        let (seen, due) = noes.due();
        for (key, request) in due {
            match host.mute(request).await {
                Ok(()) => noes.done(key),
                Err(error) => match lost_cause(&error) {
                    Some(code) => {
                        noes.done(key);
                        eprintln!("the host refused to mute a declined request ({code})");
                    }
                    None => again = true,
                },
            }
        }
        if !again {
            backoff.reset();
        }
        tokio::select! {
            () = noes.added_after(seen) => backoff.reset(),
            () = tokio::time::sleep(backoff.next_delay()), if again => {}
        }
    }
}

fn no(session_id: String, screen: String, target: BTreeMap<String, String>) -> MuteUiSessionRequest {
    MuteUiSessionRequest { session_id, screen, target: target.into_iter().collect() }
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

fn ended_for_good(code: &str) {
    eprintln!("the host ended the watch for an agent's requests ({code})");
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
                                // In the stream's order, so that the newest of two is the one that wins.
                                updates.send_in_order(Update::Agent(AgentUpdate::Request { owner, request })).await;
                            }
                        }
                        Err(LinkError::Refused(err)) if is_final(&err.code) => return ended_for_good(&err.code),
                        Ok(None) | Err(LinkError::Refused(_) | LinkError::Protocol(_)) => break,
                        Err(_) => return lost(),
                    }
                }
                if opened.elapsed() >= HEALTHY {
                    backoff.reset();
                }
            }
            Err(LinkError::Unavailable) => return lost(),
            Err(LinkError::Refused(err)) if is_final(&err.code) => return ended_for_good(&err.code),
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
    tasks: HashMap<u64, JoinHandle<()>>,
}

impl<S: WatchSource> Watches<S> {
    pub(crate) fn new(source: S, updates: Updates, lost: impl Fn() + Send + Sync + 'static) -> Self {
        Self { source, updates, lost: Arc::new(lost), tasks: HashMap::new() }
    }

    pub(crate) fn watch(&mut self, owner: u64, workspace_id: String, screens: Vec<String>) {
        let ask = Ask { workspace_id, screens };
        let task = tokio::spawn(watch(self.source.clone(), owner, ask, self.updates.clone(), self.lost.clone()));
        if let Some(old) = self.tasks.insert(owner, task) {
            old.abort();
        }
    }

    pub(crate) fn unwatch(&mut self, owner: u64) {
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

pub(crate) fn dispatch(client: &HostClient, updates: &Updates, watches: &mut Watches<HostClient>, noes: &Noes, command: AgentCommand) {
    match command {
        AgentCommand::Watch { owner, workspace_id, screens } => watches.watch(owner, workspace_id, screens),
        AgentCommand::Unwatch { owner } => watches.unwatch(owner),
        AgentCommand::Get { owner, workspace_id, request_id, asked_in } => {
            let (client, updates) = (client.clone(), updates.clone());
            tokio::spawn(async move {
                let result = get(&client, &workspace_id, request_id.clone()).await;
                updates.send(Update::Agent(AgentUpdate::Got { owner, request_id, asked_in, result }));
            });
        }
        // Told by the connection's `tell`.
        AgentCommand::Mute { session_id, screen, target } => noes.add(no(session_id, screen, target)),
    }
}

/// A command while there is no connection: there is nothing to watch, a read fails, and a no is kept.
pub(crate) fn offline(noes: &Noes, updates: &Updates, command: AgentCommand) {
    match command {
        AgentCommand::Watch { .. } | AgentCommand::Unwatch { .. } => {}
        AgentCommand::Get { owner, request_id, asked_in, .. } => {
            let result = Err(RpcFailure { code: "unavailable".to_owned() });
            updates.send(Update::Agent(AgentUpdate::Got { owner, request_id, asked_in, result }));
        }
        AgentCommand::Mute { session_id, screen, target } => noes.add(no(session_id, screen, target)),
    }
}

#[cfg(test)]
#[path = "agent_link_tests.rs"]
mod tests;
