//! What the transport tells `fugue-hostd` about its connections.

use std::sync::Arc;

use fugue_rpc::{ConnectionHooks, ConnectionId, Refusal};
use futures::future::BoxFuture;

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

    /// Hooks wired for a serving host: releases workspace state and orphans database sessions.
    pub(crate) fn for_core(core: &Arc<crate::services::Core>) -> Arc<Self> {
        let workspaces = Arc::clone(&core.workspaces);
        let database = Arc::clone(&core.database);
        Arc::new(
            Self::new(Arc::clone(&core.state), Arc::clone(&core.logger))
                .on_closed(move |id| workspaces.connection_closed(id))
                .on_closed(move |id| database.connection_closed(&id.0.to_string())),
        )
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

    /// A session's connection is kept as well: its bridge waits for the vendor's calls.
    fn is_leased(&self, id: ConnectionId) -> bool {
        self.state.is_kept(id)
    }

    /// A session's connection does not outlive its token.
    fn ended(&self, id: ConnectionId) -> BoxFuture<'static, ()> {
        self.state.session_ended(id)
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

    use fugue_platform::ids::OsRandom;
    use fugue_rpc::{current_euid, ShutdownHandle};

    use super::*;
    use crate::services::sessiontools::SessionTokens;
    use crate::state::ClientKind;

    #[test]
    fn a_session_connection_is_kept_and_takes_no_lease() {
        let dir = std::env::temp_dir().join(format!("fugue-hostd-hooks-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state = HostState::for_test(ShutdownHandle::new().0);
        let logger = Arc::new(HostLogger::open(&dir, current_euid().unwrap(), LogLevel::Info).unwrap());
        let hooks = HostHooks::new(Arc::clone(&state), logger);
        let tokens = SessionTokens::new(Arc::new(OsRandom));
        let (token, _grant) = tokens.mint("s", "assistant", "w").unwrap();
        let id = ConnectionId(1);

        hooks.accepted(id);
        let binding = tokens.verify(&token).unwrap();
        let revoked = tokens.revocation(&binding).unwrap();
        state.attach_session(id, binding, revoked).unwrap();
        assert!(hooks.is_leased(id), "the bridge would be closed after the handshake timeout");
        assert_eq!(state.client_counts().total, 0);
        hooks.closed(id);
        assert!(!hooks.is_leased(id));
        let _ = std::fs::remove_dir_all(&dir);
    }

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
