use fugue_rpc::{ConnectionId, ErrorCode, ShutdownHandle};
use tokio::time::sleep;

use super::*;
use crate::state::ClientKind;

const SHORT: Duration = Duration::from_millis(1);

fn watched() -> Arc<HostState> {
    let state = HostState::for_test(ShutdownHandle::new().0);
    tokio::spawn(stop_when_unused(Arc::clone(&state), APP_IDLE_GRACE, watch::channel(0).1));
    state
}

/// A host whose stop would cut one piece of work until the sender says otherwise.
fn at_work() -> (Arc<HostState>, watch::Sender<usize>) {
    let state = HostState::for_test(ShutdownHandle::new().0);
    let (count, counted) = watch::channel(1);
    tokio::spawn(stop_when_unused(Arc::clone(&state), APP_IDLE_GRACE, counted));
    (state, count)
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

    assert!(!state.stop_if_unused(&state.leases()));

    assert!(!state.is_draining());
}

#[tokio::test(start_paused = true)]
async fn the_stop_waits_for_the_work_it_would_cut() {
    let (state, count) = at_work();
    sleep(APP_IDLE_GRACE * 3).await;
    assert!(!state.is_draining());
    // A client that joins meanwhile keeps the host, also once the work is done.
    lease(&state, 1, ClientKind::App);
    count.send_replace(0);
    sleep(APP_IDLE_GRACE * 3).await;
    assert!(!state.is_draining());

    count.send_replace(1);
    state.release_conn(ConnectionId(1));
    sleep(APP_IDLE_GRACE * 3).await;
    assert!(!state.is_draining());
    count.send_replace(0);
    sleep(SHORT).await;
    assert!(state.is_draining());
}

#[tokio::test(start_paused = true)]
async fn work_that_never_ends_does_not_keep_the_host_for_ever() {
    let (state, _count) = at_work();
    sleep(APP_IDLE_GRACE + AT_WORK_LIMIT - SHORT).await;
    assert!(!state.is_draining());
    sleep(SHORT * 2).await;
    assert!(state.is_draining());
}

/// The grace can run out before the waiter is told of a client that came and went: both are
/// ready when it next runs, and whichever it looks at first, a whole grace starts again.
#[tokio::test(start_paused = true)]
async fn a_client_that_came_and_went_as_the_grace_ran_out_starts_a_new_one() {
    // Which of the two is looked at first is chosen at random.
    for run in 0..32 {
        let state = HostState::for_test(ShutdownHandle::new().0);
        let mut stop = std::pin::pin!(stop_when_unused(Arc::clone(&state), APP_IDLE_GRACE, watch::channel(0).1));
        assert!(futures::poll!(stop.as_mut()).is_pending());
        tokio::time::advance(APP_IDLE_GRACE + SHORT).await;
        lease(&state, 1, ClientKind::Cli);
        state.release_conn(ConnectionId(1));

        assert!(futures::poll!(stop.as_mut()).is_pending(), "run {run}");
        assert!(!state.is_draining(), "run {run}");
    }
}
