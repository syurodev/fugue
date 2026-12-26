//! What the transport tells `fugue-hostd` about its connections.

use std::sync::Arc;

use fugue_rpc::{ConnectionHooks, ConnectionId, Refusal};

use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::state::HostState;

/// Told that a connection closed, after its lease is gone. It must not block.
type Closed = Box<dyn Fn(ConnectionId) + Send + Sync>;

pub struct HostHooks {
    state: Arc<HostState>,
    logger: Arc<HostLogger>,
    closed: Vec<Closed>,
}

impl HostHooks {
    pub fn new(state: Arc<HostState>, logger: Arc<HostLogger>) -> Self {
        Self { state, logger, closed: Vec::new() }
    }

    /// Also tells `closed` of each connection that closes.
    #[must_use]
    pub fn on_closed(mut self, closed: impl Fn(ConnectionId) + Send + Sync + 'static) -> Self {
        self.closed.push(Box::new(closed));
        self
    }
}

impl ConnectionHooks for HostHooks {
    fn accepted(&self, id: ConnectionId) {
        self.state.open_conn(id);
    }

    fn is_leased(&self, id: ConnectionId) -> bool {
        self.state.require_leased(id).is_ok()
    }

    fn closed(&self, id: ConnectionId) {
        self.state.release_conn(id);
        self.closed.iter().for_each(|closed| closed(id));
    }

    fn refused(&self, reason: Refusal, count: u64) {
        let why = match reason {
            Refusal::ConnectionCap => "the connection cap is reached",
            Refusal::PeerUid => "the peer is another user",
            Refusal::Accept => "accept failed",
        };
        self.logger.log(LogLevel::Warn, &format!("{count} connection(s) refused: {why}"));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use fugue_rpc::{current_euid, ShutdownHandle};

    use super::*;
    use crate::state::ClientKind;

    #[test]
    fn a_lease_is_reported_released_and_a_refusal_logged() {
        let dir = std::env::temp_dir().join(format!("fugue-hostd-hooks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (handle, _rx) = ShutdownHandle::new();
        let state = HostState::for_test(handle);
        let logger = Arc::new(HostLogger::open(&dir, current_euid().unwrap(), LogLevel::Info).unwrap());
        let told = Arc::new(Mutex::new(Vec::new()));
        let (heard, leases) = (Arc::clone(&told), Arc::clone(&state));
        let hooks = HostHooks::new(Arc::clone(&state), Arc::clone(&logger))
            .on_closed(move |id| heard.lock().unwrap().push((id, leases.require_leased(id).is_ok())));
        let id = ConnectionId(1);

        hooks.accepted(id);
        assert!(!hooks.is_leased(id), "a connection without a hello holds no lease");
        state.begin_hello(id).unwrap();
        state.lease_hello(id, ClientKind::Cli).unwrap();
        assert!(hooks.is_leased(id));
        hooks.closed(id);
        assert!(!hooks.is_leased(id));
        assert_eq!(state.client_counts().total, 0);
        assert_eq!(*told.lock().unwrap(), [(id, false)], "told once, after the lease is gone");

        hooks.refused(Refusal::PeerUid, 3);
        let log = std::fs::read_to_string(logger.path()).unwrap();
        assert!(log.contains("3 connection(s) refused: the peer is another user"), "{log}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
