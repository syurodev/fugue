//! Shared in-memory state for `fugue-hostd`: leases, incarnation, heavy slot and shutdown coordination.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use fugue_rpc::{ConnectionId, ErrorCode, RpcError, RpcResult, ShutdownHandle};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

use crate::discovery::format_rfc3339_utc;

/// Current Host API version served by `fugue-hostd`.
pub const API_VERSION_V1: &str = "v1";

static INCARNATION_COUNTER: AtomicU64 = AtomicU64::new(1);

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnPhase {
    /// Served, no `Hello` in progress or done.
    Open,
    Acquiring,
    Leased(ClientKind),
}

/// Process-lifetime host state shared across RPC handlers.
pub struct HostState {
    pub incarnation_id: String,
    pub host_version: String,
    pub supported_api_versions: Vec<String>,
    pub started_at_secs: i64,
    pub started_at_nanos: i32,
    pub started_at_rfc3339: String,
    conns: Mutex<HashMap<ConnectionId, ConnPhase>>,
    last_app_activity: Mutex<Option<SystemTime>>,
    heavy_slot: Arc<Semaphore>,
    shutdown: ShutdownHandle,
    stream_end_tx: watch::Sender<bool>,
    stream_end_rx: watch::Receiver<bool>,
}

impl HostState {
    /// Initializes host state for a new daemon incarnation.
    pub fn new(shutdown: ShutdownHandle) -> Arc<Self> {
        let now = SystemTime::now();
        let dur = now.duration_since(UNIX_EPOCH).unwrap_or_default();
        let seq = INCARNATION_COUNTER.fetch_add(1, Ordering::Relaxed);
        let incarnation_id = format!("rust-{}-{}-{seq}", std::process::id(), dur.as_nanos());
        let (stream_end_tx, stream_end_rx) = watch::channel(false);

        Arc::new(Self {
            incarnation_id,
            host_version: env!("CARGO_PKG_VERSION").to_string(),
            supported_api_versions: vec![API_VERSION_V1.to_string()],
            started_at_secs: i64::try_from(dur.as_secs()).unwrap_or(i64::MAX),
            started_at_nanos: i32::try_from(dur.subsec_nanos()).unwrap_or(0),
            started_at_rfc3339: format_rfc3339_utc(now),
            conns: Mutex::new(HashMap::new()),
            last_app_activity: Mutex::new(None),
            heavy_slot: Arc::new(Semaphore::new(1)),
            shutdown,
            stream_end_tx,
            stream_end_rx,
        })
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
            _ => Err(RpcError::new(ErrorCode::FailedPrecondition, "this connection already negotiated a hello")),
        })
    }

    fn advance(&self, conn_id: ConnectionId, to: ConnPhase, check: impl FnOnce(ConnPhase) -> RpcResult<()>) -> RpcResult<()> {
        let mut conns = self.conns.lock().map_err(|_| RpcError::new(ErrorCode::Internal, "connection state lock poisoned"))?;
        let phase = conns.get_mut(&conn_id).ok_or_else(|| RpcError::new(ErrorCode::Unavailable, "the connection is closed"))?;
        check(*phase)?;
        *phase = to;
        Ok(())
    }

    /// Rolls back a failed hello attempt so the client may retry.
    pub fn fail_hello(&self, conn_id: ConnectionId) {
        if let Ok(mut conns) = self.conns.lock() {
            if let Some(phase @ ConnPhase::Acquiring) = conns.get_mut(&conn_id) {
                *phase = ConnPhase::Open;
            }
        }
    }

    /// Completes hello negotiation and records the client lease.
    pub fn lease_hello(&self, conn_id: ConnectionId, kind: ClientKind) -> RpcResult<()> {
        self.advance(conn_id, ConnPhase::Leased(kind), |_| Ok(()))?;
        if matches!(kind, ClientKind::App | ClientKind::AppBackground) {
            if let Ok(mut last) = self.last_app_activity.lock() {
                *last = Some(SystemTime::now());
            }
        }
        Ok(())
    }

    /// Ensures the connection completed `Hello` before calling any other RPC.
    pub fn require_leased(&self, conn_id: ConnectionId) -> RpcResult<ClientKind> {
        let conns = self.conns.lock().map_err(|_| RpcError::new(ErrorCode::Internal, "connection state lock poisoned"))?;
        match conns.get(&conn_id) {
            Some(ConnPhase::Leased(kind)) => Ok(*kind),
            _ => Err(RpcError::new(ErrorCode::PermissionDenied, "call hello before any other rpc")),
        }
    }

    /// Returns the timestamp of the most recent `App` / `AppBackground` lease activity.
    #[cfg(test)]
    pub fn last_app_activity(&self) -> Option<SystemTime> {
        self.last_app_activity.lock().ok().and_then(|g| *g)
    }

    /// Releases a connection's lease when the underlying socket closes.
    pub fn release_conn(&self, conn_id: ConnectionId) {
        let released_app = match self.conns.lock() {
            Ok(mut conns) => {
                let was_app = matches!(conns.remove(&conn_id), Some(ConnPhase::Leased(ClientKind::App | ClientKind::AppBackground)));
                let remaining_app = conns.values().any(|p| matches!(p, ConnPhase::Leased(ClientKind::App | ClientKind::AppBackground)));
                was_app && !remaining_app
            }
            Err(_) => false,
        };
        if released_app {
            if let Ok(mut last) = self.last_app_activity.lock() {
                *last = Some(SystemTime::now());
            }
        }
    }

    /// Counts currently leased connections grouped by client kind.
    pub fn client_counts(&self) -> ClientCounts {
        let mut counts = ClientCounts::default();
        if let Ok(conns) = self.conns.lock() {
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
        }
        counts
    }

    /// Returns a receiver that resolves to `true` when streams must end for shutdown.
    pub fn stream_end_rx(&self) -> watch::Receiver<bool> {
        self.stream_end_rx.clone()
    }

    /// Signals all open streams to end cleanly and triggers server graceful shutdown.
    pub fn trigger_shutdown(&self, force: bool) {
        let _ = self.stream_end_tx.send(true);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_lease_lifecycle_and_counts() {
        let (handle, _rx) = ShutdownHandle::new();
        let state = HostState::new(handle);
        let c1 = ConnectionId(1);
        let c2 = ConnectionId(2);
        state.open_conn(c1);
        state.open_conn(c2);

        assert_eq!(state.require_leased(c1).unwrap_err().code(), ErrorCode::PermissionDenied);
        state.begin_hello(c1).unwrap();
        assert_eq!(state.begin_hello(c1).unwrap_err().code(), ErrorCode::FailedPrecondition);
        state.fail_hello(c1);
        state.begin_hello(c1).unwrap();
        assert!(state.last_app_activity().is_none());
        state.lease_hello(c1, ClientKind::App).unwrap();
        let after_lease = state.last_app_activity().unwrap();
        state.begin_hello(c2).unwrap();
        state.lease_hello(c2, ClientKind::Cli).unwrap();

        let counts = state.client_counts();
        assert_eq!(counts.app, 1);
        assert_eq!(counts.cli, 1);
        assert_eq!(counts.total, 2);

        state.release_conn(c1);
        let after_disconnect = state.last_app_activity().unwrap();
        assert!(after_disconnect >= after_lease);
        assert_eq!(state.client_counts().total, 1);
        assert_eq!(state.require_leased(c1).unwrap_err().code(), ErrorCode::PermissionDenied);
    }

    #[test]
    fn negotiates_v1_or_returns_none() {
        let (handle, _rx) = ShutdownHandle::new();
        let state = HostState::new(handle);
        assert_eq!(state.negotiate_version(&["v1".to_string()]).as_deref(), Some("v1"));
        assert_eq!(state.negotiate_version(&["v9".to_string()]), None);
    }

    #[test]
    fn a_hello_outliving_its_connection_leaves_no_lease() {
        let (handle, _rx) = ShutdownHandle::new();
        let state = HostState::new(handle);
        let id = ConnectionId(1);
        state.open_conn(id);
        state.begin_hello(id).unwrap();
        state.release_conn(id);
        assert_eq!(state.lease_hello(id, ClientKind::Cli).unwrap_err().code(), ErrorCode::Unavailable);
        assert_eq!(state.begin_hello(id).unwrap_err().code(), ErrorCode::Unavailable);
        assert!(state.require_leased(id).is_err());
        assert_eq!(state.client_counts().total, 0);
    }

    /// The release and the wake-up for the shutdown race across threads.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_slot_freed_by_shutdown_is_not_granted_to_a_waiter() {
        for round in 0..4000 {
            let (handle, _rx) = ShutdownHandle::new();
            let state = HostState::new(handle);
            let held = state.acquire_heavy_slot().await.unwrap();
            let waiters: Vec<_> = (0..4)
                .map(|_| {
                    let state = Arc::clone(&state);
                    tokio::spawn(async move { state.acquire_heavy_slot().await.is_some() })
                })
                .collect();
            for _ in 0..round % 8 {
                tokio::task::yield_now().await;
            }
            state.trigger_shutdown(false);
            drop(held);
            for waiter in waiters {
                assert!(!waiter.await.unwrap(), "round {round}: the slot was granted after shutdown started");
            }
        }
    }
}
