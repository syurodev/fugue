use fugue_rpc::{ConnectionId, ErrorCode, ShutdownHandle};
use tokio::time::sleep;

use super::*;
use crate::state::ClientKind;

const SHORT: Duration = Duration::from_millis(1);

fn watched() -> Arc<HostState> {
    let state = HostState::for_test(ShutdownHandle::new().0);
    tokio::spawn(stop_when_unused(Arc::clone(&state), APP_IDLE_GRACE));
    state
}

fn lease(state: &HostState, id: u64, kind: ClientKind) {
    state.open_conn(ConnectionId(id));
    state.begin_hello(ConnectionId(id)).unwrap();
    state.lease_hello(ConnectionId(id), kind).unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_host_nobody_joins_stops_after_the_grace() {
    let state = watched();
    // A connection that says no Hello is no client.
    state.open_conn(ConnectionId(1));
    sleep(APP_IDLE_GRACE - SHORT).await;
    assert!(!state.is_draining());
    sleep(SHORT * 2).await;
    assert!(state.is_draining());

    state.open_conn(ConnectionId(2));
    state.begin_hello(ConnectionId(2)).unwrap();
    let refused = state.lease_hello(ConnectionId(2), ClientKind::App).unwrap_err();
    assert_eq!(refused.code(), ErrorCode::Unavailable);
    assert_eq!(state.client_counts().total, 0);
}

#[tokio::test(start_paused = true)]
async fn any_client_keeps_the_host_and_the_last_one_starts_a_whole_grace() {
    for kind in [ClientKind::Tui, ClientKind::Cli, ClientKind::App, ClientKind::AppBackground] {
        let state = watched();
        sleep(APP_IDLE_GRACE - SHORT).await;
        lease(&state, 1, kind);
        lease(&state, 2, ClientKind::Cli);
        sleep(APP_IDLE_GRACE * 3).await;
        assert!(!state.is_draining(), "{kind:?}");
        state.release_conn(ConnectionId(2));
        sleep(APP_IDLE_GRACE * 3).await;
        assert!(!state.is_draining(), "{kind:?}: one client is left");

        state.release_conn(ConnectionId(1));
        sleep(APP_IDLE_GRACE - SHORT).await;
        assert!(!state.is_draining(), "{kind:?}");
        sleep(SHORT * 2).await;
        assert!(state.is_draining(), "{kind:?}");
    }
}

/// A client that comes and goes within one grace starts it again, though the count it leaves is
/// the one it found.
#[tokio::test(start_paused = true)]
async fn a_short_visit_starts_the_grace_again() {
    let state = watched();
    sleep(APP_IDLE_GRACE / 2).await;
    lease(&state, 1, ClientKind::App);
    state.release_conn(ConnectionId(1));
    sleep(APP_IDLE_GRACE - SHORT).await;
    assert!(!state.is_draining());
    sleep(SHORT * 2).await;
    assert!(state.is_draining());
}

/// The last look before the drain: a lease the loop has not yet heard of keeps the host.
#[tokio::test]
async fn a_lease_taken_as_the_grace_ends_keeps_the_host() {
    let state = HostState::for_test(ShutdownHandle::new().0);
    lease(&state, 1, ClientKind::App);

    assert!(!state.stop_if_unused());

    assert!(!state.is_draining());
}
