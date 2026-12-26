//! Shared in-memory state for `fugue-hostd`: leases, incarnation, heavy slot and shutdown coordination.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use fugue_platform::clock::rfc3339_utc;
use fugue_platform::errcode::{Code, Error};
use fugue_rpc::{ConnectionId, RpcResult, ShutdownHandle};
use futures::future::BoxFuture;
use tokio::sync::{oneshot, watch, OwnedSemaphorePermit, Semaphore};

use crate::errors::rpc_error;
use crate::events::EventHub;
use crate::host_topic;
use crate::services::sessiontools::SessionBinding;

/// Current Host API version served by `fugue-hostd`.
pub const API_VERSION_V1: &str = "v1";

/// Negotiated client principal kind matching `fugue.host.v1.ClientKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClientKind {
    Tui,
    Cli,
    App,
    AppBackground,
}

/// Snapshot of active leased client counts by kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClientCounts {
    pub tui: u32,
    pub cli: u32,
    pub app: u32,
    pub app_background: u32,
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConnPhase {
    /// Served, no `Hello` in progress or done.
    Open,
    Acquiring,
    Leased(ClientKind),
    /// The session principal: it attached a session token. It holds no lease, is counted as no
    /// client and stays what it is until it closes.
    Session(SessionBinding),
}

const SESSION_REFUSED: &str = "the session principal may not call this rpc";
/// Attached connections one run of a session may hold, far more than its bridges need. Without
/// it one session could take every connection of the host.
const SESSION_CONNECTIONS_PER_RUN: usize = 8;

/// Process-lifetime host state shared across RPC handlers.
pub struct HostState {
    pub incarnation_id: String,
    pub host_version: String,
    pub supported_api_versions: Vec<String>,
    pub started_at_secs: i64,
    pub started_at_nanos: i32,
    pub started_at_rfc3339: String,
    conns: Mutex<HashMap<ConnectionId, ConnPhase>>,
    /// Where an attach hands a connection the revocation of its token.
    ends: Mutex<HashMap<ConnectionId, oneshot::Sender<watch::Receiver<()>>>>,
    last_app_activity: Mutex<Option<SystemTime>>,
    heavy_slot: Arc<Semaphore>,
    shutdown: ShutdownHandle,
    stream_end_tx: watch::Sender<bool>,
    stream_end_rx: watch::Receiver<bool>,
    draining: AtomicBool,
    /// How many connections hold a lease.
    leases: watch::Sender<u32>,
    hub: Arc<EventHub>,
    forced_exit: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
    drain_start: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// What this host says it is (Hello, the status, `host.json`, `--version`). It names the Rust host,
/// so that Settings tells it from a Go one; no client compares it.
pub(crate) const HOST_VERSION: &str = concat!("rust-", env!("CARGO_PKG_VERSION"));

impl HostState {
    /// Initializes host state for a new daemon incarnation.
    pub(crate) fn new(shutdown: ShutdownHandle, hub: Arc<EventHub>) -> Arc<Self> {
        let now = SystemTime::now();
        let dur = now.duration_since(UNIX_EPOCH).unwrap_or_default();
        let (stream_end_tx, stream_end_rx) = watch::channel(false);

        Arc::new(Self {
            incarnation_id: hub.incarnation().to_string(),
            host_version: HOST_VERSION.to_string(),
            supported_api_versions: vec![API_VERSION_V1.to_string()],
            started_at_secs: i64::try_from(dur.as_secs()).unwrap_or(i64::MAX),
            started_at_nanos: i32::try_from(dur.subsec_nanos()).unwrap_or(0),
            started_at_rfc3339: rfc3339_utc(now),
            conns: Mutex::new(HashMap::new()),
            ends: Mutex::default(),
            last_app_activity: Mutex::new(None),
            heavy_slot: Arc::new(Semaphore::new(1)),
            shutdown,
            stream_end_tx,
            stream_end_rx,
            draining: AtomicBool::new(false),
            leases: watch::Sender::new(0),
            hub,
            forced_exit: Mutex::default(),
            drain_start: Mutex::default(),
        })
    }

    /// What must still happen when the process ends without closing its services: it runs on the
    /// stop thread, so it may neither wait nor need the runtime. In the order registered.
    pub(crate) fn on_forced_exit(&self, last: impl Fn() + Send + Sync + 'static) {
        self.forced_exit.lock().unwrap_or_else(PoisonError::into_inner).push(Box::new(last));
    }

    /// Called before every exit that skips the close of the services.
    pub(crate) fn before_forced_exit(&self) {
        for last in self.forced_exit.lock().unwrap_or_else(PoisonError::into_inner).iter() {
            last();
        }
    }

    /// What happens first when the drain starts, before the server hears of it and drops its
    /// socket. Run at once when the drain is under way already.
    pub(crate) fn on_drain(&self, first: impl FnOnce() + Send + 'static) {
        let mut registered = self.drain_start.lock().unwrap_or_else(PoisonError::into_inner);
        if self.is_draining() {
            first();
        } else {
            *registered = Some(Box::new(first));
        }
    }

    /// A state with a hub of its own and no topic.
    #[cfg(test)]
    pub(crate) fn for_test(shutdown: ShutdownHandle) -> Arc<Self> {
        Self::new(shutdown, EventHub::new("test".to_string()))
    }

    /// Negotiates the highest common API version from the client's supported list.
    pub fn negotiate_version(&self, client_versions: &[String]) -> Option<String> {
        for v in self.supported_api_versions.iter().rev() {
            if client_versions.iter().any(|cv| cv == v) {
                return Some(v.clone());
            }
        }
        None
    }

    /// Records a connection the server is about to serve. Only such a one can take a lease, so a
    /// `Hello` still running after its connection closed leaves nothing behind.
    pub fn open_conn(&self, conn_id: ConnectionId) {
        if let Ok(mut conns) = self.conns.lock() {
            conns.insert(conn_id, ConnPhase::Open);
        }
    }

    /// Transitions a connection from un-helloed to `Acquiring`.
    pub fn begin_hello(&self, conn_id: ConnectionId) -> RpcResult<()> {
        self.advance(conn_id, ConnPhase::Acquiring, |phase| match phase {
            ConnPhase::Open => Ok(()),
            ConnPhase::Session(_) => Err(refused(Code::PermissionDenied, SESSION_REFUSED)),
            _ => Err(refused(Code::FailedPrecondition, "this connection already negotiated a hello")),
        })
    }

    fn advance(&self, conn_id: ConnectionId, to: ConnPhase, check: impl FnOnce(&ConnPhase) -> RpcResult<()>) -> RpcResult<()> {
        let mut conns = self.conns.lock().map_err(|_| refused(Code::Internal, "connection state lock poisoned"))?;
        let phase = conns.get_mut(&conn_id).ok_or_else(|| refused(Code::Unavailable, "the connection is closed"))?;
        check(phase)?;
        *phase = to;
        Ok(())
    }

    /// Refuses a connection that cannot attach, and changes nothing: asked before the peer is
    /// looked for, which costs a scan of the process table.
    pub(crate) fn require_open(&self, conn_id: ConnectionId) -> RpcResult<()> {
        self.advance(conn_id, ConnPhase::Open, only_open)
    }

    /// Makes a connection that has said nothing else the session principal of `binding`. It is
    /// closed once `revoked` closes: see [`Self::session_ended`].
    pub(crate) fn attach_session(&self, conn_id: ConnectionId, binding: SessionBinding, revoked: watch::Receiver<()>) -> RpcResult<()> {
        {
            let mut conns = self.conns.lock().map_err(|_| refused(Code::Internal, "connection state lock poisoned"))?;
            let held = conns.values().filter(|phase| matches!(phase, ConnPhase::Session(held) if *held == binding)).count();
            let phase = conns.get_mut(&conn_id).ok_or_else(|| refused(Code::Unavailable, "the connection is closed"))?;
            only_open(phase)?;
            if held >= SESSION_CONNECTIONS_PER_RUN {
                return Err(refused(Code::FailedPrecondition, "this session has too many attached connections"));
            }
            *phase = ConnPhase::Session(binding);
        }
        if let Some(tell) = self.ends().remove(&conn_id) {
            let _ = tell.send(revoked);
        }
        Ok(())
    }

    /// Resolves once the token `conn_id` attaches with is revoked, and never for a connection
    /// that attaches none. Asked once, before the connection is served.
    pub(crate) fn session_ended(&self, conn_id: ConnectionId) -> BoxFuture<'static, ()> {
        let (tell, told) = oneshot::channel();
        self.ends().insert(conn_id, tell);
        Box::pin(async move {
            match told.await {
                // Nothing is ever sent: it fails once the token is gone.
                Ok(mut revoked) => drop(revoked.changed().await),
                Err(_) => std::future::pending().await,
            }
        })
    }

    #[cfg(test)]
    pub(crate) fn ends_held(&self) -> usize {
        self.ends().len()
    }

    fn ends(&self) -> MutexGuard<'_, HashMap<ConnectionId, oneshot::Sender<watch::Receiver<()>>>> {
        self.ends.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What an attached connection is bound to; every other connection is refused.
    pub(crate) fn session_binding(&self, conn_id: ConnectionId) -> RpcResult<SessionBinding> {
        let conns = self.conns.lock().map_err(|_| refused(Code::Internal, "connection state lock poisoned"))?;
        match conns.get(&conn_id) {
            Some(ConnPhase::Session(binding)) => Ok(binding.clone()),
            _ => Err(refused(Code::PermissionDenied, "only an attached session may call this rpc")),
        }
    }

    /// Whether a connection is kept past the handshake timeout: a leased client or a session.
    pub(crate) fn is_kept(&self, conn_id: ConnectionId) -> bool {
        self.conns.lock().is_ok_and(|conns| matches!(conns.get(&conn_id), Some(ConnPhase::Leased(_) | ConnPhase::Session(_))))
    }

    /// Rolls back a failed hello attempt so the client may retry.
    pub fn fail_hello(&self, conn_id: ConnectionId) {
        if let Ok(mut conns) = self.conns.lock() {
            if let Some(phase @ ConnPhase::Acquiring) = conns.get_mut(&conn_id) {
                *phase = ConnPhase::Open;
            }
        }
    }

    /// Completes hello negotiation and records the client lease. A host that drains takes no new
    /// one: its client would be told it is served by a process about to exit.
    pub fn lease_hello(&self, conn_id: ConnectionId, kind: ClientKind) -> RpcResult<()> {
        self.advance(conn_id, ConnPhase::Leased(kind), |phase| match phase {
            ConnPhase::Session(_) => Err(refused(Code::PermissionDenied, SESSION_REFUSED)),
            _ if self.is_draining() => Err(refused(Code::Unavailable, "the host is shutting down")),
            _ => Ok(()),
        })?;
        self.publish_clients();
        if matches!(kind, ClientKind::App | ClientKind::AppBackground) {
            if let Ok(mut last) = self.last_app_activity.lock() {
                *last = Some(SystemTime::now());
            }
        }
        Ok(())
    }

    /// Ensures the connection completed `Hello` before calling any other RPC.
    pub fn require_leased(&self, conn_id: ConnectionId) -> RpcResult<ClientKind> {
        let conns = self.conns.lock().map_err(|_| refused(Code::Internal, "connection state lock poisoned"))?;
        match conns.get(&conn_id) {
            Some(ConnPhase::Leased(kind)) => Ok(*kind),
            Some(ConnPhase::Session(_)) => Err(refused(Code::PermissionDenied, SESSION_REFUSED)),
            _ => Err(refused(Code::PermissionDenied, "call hello before any other rpc")),
        }
    }

    /// Returns the timestamp of the most recent `App` / `AppBackground` lease activity.
    #[cfg(test)]
    pub fn last_app_activity(&self) -> Option<SystemTime> {
        self.last_app_activity.lock().ok().and_then(|g| *g)
    }

    /// Releases a connection's lease when the underlying socket closes.
    pub fn release_conn(&self, conn_id: ConnectionId) {
        self.ends().remove(&conn_id);
        let (released, released_app) = match self.conns.lock() {
            Ok(mut conns) => {
                let phase = conns.remove(&conn_id);
                let was_app = matches!(phase, Some(ConnPhase::Leased(ClientKind::App | ClientKind::AppBackground)));
                let remaining_app = conns.values().any(|p| matches!(p, ConnPhase::Leased(ClientKind::App | ClientKind::AppBackground)));
                (matches!(phase, Some(ConnPhase::Leased(_))), was_app && !remaining_app)
            }
            Err(_) => (false, false),
        };
        if released {
            self.publish_clients();
        }
        if released_app {
            if let Ok(mut last) = self.last_app_activity.lock() {
                *last = Some(SystemTime::now());
            }
        }
    }

    /// Whether a drain has begun.
    pub(crate) fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    /// Publishes the lease counts. They are read and sent under one lock, so that an older count
    /// never follows a newer one.
    fn publish_clients(&self) {
        if let Ok(conns) = self.conns.lock() {
            let counts = count(&conns);
            self.leases.send_if_modified(|held| std::mem::replace(held, counts.total) != counts.total);
            host_topic::publish_clients(&self.hub, counts, self.is_draining());
        }
    }

    /// The number of leases held, as it changes.
    pub(crate) fn leases(&self) -> watch::Receiver<u32> {
        self.leases.subscribe()
    }

    /// Starts the drain if no connection holds a lease; true once a drain is under way. The lock
    /// is held over both, so that a lease is either seen here or refused by the drain.
    pub(crate) fn stop_if_unused(&self) -> bool {
        let Ok(conns) = self.conns.lock() else { return false };
        if count(&conns).total == 0 {
            self.trigger_shutdown(false, "idle_grace");
        }
        self.is_draining()
    }

    /// Counts currently leased connections grouped by client kind.
    pub fn client_counts(&self) -> ClientCounts {
        self.conns.lock().map(|conns| count(&conns)).unwrap_or_default()
    }

    /// Returns a receiver that resolves to `true` when streams must end for shutdown.
    pub fn stream_end_rx(&self) -> watch::Receiver<bool> {
        self.stream_end_rx.clone()
    }

    /// Tells the host topic once that the host drains, ends the open streams cleanly and starts
    /// the server's shutdown.
    pub fn trigger_shutdown(&self, force: bool, reason: &str) {
        // Only the first caller ends the streams: a second one could do it before the first has
        // published, and the news would be lost.
        if !self.draining.swap(true, Ordering::AcqRel) {
            if let Some(first) = self.drain_start.lock().unwrap_or_else(PoisonError::into_inner).take() {
                first();
            }
            host_topic::publish_draining(&self.hub, reason);
            self.hub.end_streams();
            let _ = self.stream_end_tx.send(true);
        }
        self.shutdown.trigger(force);
    }

    /// Acquires the single heavy-command slot, returning `None` if shutdown started while waiting.
    pub async fn acquire_heavy_slot(&self) -> Option<OwnedSemaphorePermit> {
        let mut end_rx = self.stream_end_rx();
        if *end_rx.borrow() {
            return None;
        }
        let permit = tokio::select! {
            _ = end_rx.changed() => return None,
            permit = Arc::clone(&self.heavy_slot).acquire_owned() => permit.ok(),
        };
        // Shutdown ends the held stream, which frees the slot: the waiter can take it before it
        // is woken for the shutdown, so look again now that it has the slot.
        permit.filter(|_| !*self.stream_end_rx.borrow())
    }
}

fn only_open(phase: &ConnPhase) -> RpcResult<()> {
    match phase {
        ConnPhase::Open => Ok(()),
        _ => Err(refused(Code::PermissionDenied, "this connection cannot attach a session")),
    }
}

fn refused(code: Code, message: &'static str) -> fugue_rpc::RpcError {
    rpc_error(&Error::new(code, message))
}

fn count(conns: &HashMap<ConnectionId, ConnPhase>) -> ClientCounts {
    let mut counts = ClientCounts::default();
    for phase in conns.values() {
        if let ConnPhase::Leased(kind) = phase {
            match kind {
                ClientKind::Tui => counts.tui += 1,
                ClientKind::Cli => counts.cli += 1,
                ClientKind::App => counts.app += 1,
                ClientKind::AppBackground => counts.app_background += 1,
            }
            counts.total += 1;
        }
    }
    counts
}

#[cfg(test)]
#[path = "tests/state.rs"]
mod tests;
