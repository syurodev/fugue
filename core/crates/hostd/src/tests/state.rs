use fugue_platform::ids::OsRandom;
use fugue_rpc::ErrorCode;

use super::*;
use crate::services::sessiontools::SessionTokens;

#[test]
fn hello_lease_lifecycle_and_counts() {
    let (handle, _rx) = ShutdownHandle::new();
    let state = HostState::for_test(handle);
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
fn what_is_first_in_a_drain_runs_before_the_server_hears_of_it_and_once() {
    let (handle, stopping) = ShutdownHandle::new();
    let state = HostState::for_test(handle);
    let (ran, runs) = std::sync::mpsc::channel();
    let early = ran.clone();
    state.on_drain(move || early.send(stopping.borrow().is_none()).unwrap());

    state.trigger_shutdown(false, "test");
    state.trigger_shutdown(true, "test");
    assert_eq!(runs.try_iter().collect::<Vec<_>>(), [true]);

    // Registered too late: at once.
    state.on_drain(move || ran.send(false).unwrap());
    assert_eq!(runs.try_iter().collect::<Vec<_>>(), [false]);
}

#[test]
fn the_session_principal_is_kept_apart_from_every_other() {
    let (handle, _rx) = ShutdownHandle::new();
    let state = HostState::for_test(handle);
    let tokens = SessionTokens::new(Arc::new(OsRandom));
    let (token, _grant) = tokens.mint("s-1", "assistant", "w").unwrap();
    let binding = tokens.verify(&token).unwrap();
    let revoked = tokens.revocation(&binding).unwrap();
    let [session, client, greeting, silent] = [1, 2, 3, 4].map(ConnectionId);
    [session, client, greeting, silent].into_iter().for_each(|id| state.open_conn(id));
    state.begin_hello(client).unwrap();
    state.lease_hello(client, ClientKind::App).unwrap();
    state.begin_hello(greeting).unwrap();

    state.attach_session(session, binding.clone(), revoked.clone()).unwrap();
    assert_eq!(state.session_binding(session).unwrap().session_id, "s-1");
    for refused in [
        state.require_leased(session).map(drop),
        state.begin_hello(session),
        state.lease_hello(session, ClientKind::App),
        state.attach_session(session, binding.clone(), revoked.clone()),
        state.attach_session(client, binding.clone(), revoked.clone()),
        state.attach_session(greeting, binding, revoked),
    ] {
        assert_eq!(refused.unwrap_err().code(), ErrorCode::PermissionDenied);
    }
    assert_eq!(state.require_leased(session).unwrap_err().message(), "the session principal may not call this rpc");
    for other in [client, greeting, silent, ConnectionId(9)] {
        assert_eq!(state.session_binding(other).unwrap_err().code(), ErrorCode::PermissionDenied);
    }
    assert!(state.is_kept(session) && state.is_kept(client) && !state.is_kept(greeting) && !state.is_kept(silent));
    assert_eq!(state.client_counts().total, 1, "a session is no client");
    state.release_conn(client);
    assert!(state.stop_if_unused(&state.leases()), "a session alone keeps no host");

    state.release_conn(session);
    assert!(!state.is_kept(session));
    assert!(state.session_binding(session).is_err());
}

#[test]
fn a_released_connection_leaves_nothing_behind_for_its_end() {
    let state = HostState::for_test(ShutdownHandle::new().0);
    for conn in [1, 2].map(ConnectionId) {
        drop(state.session_ended(conn));
        state.open_conn(conn);
    }
    assert_eq!(state.ends_held(), 2);
    state.release_conn(ConnectionId(1));
    assert_eq!(state.ends_held(), 1);
    state.release_conn(ConnectionId(2));
    assert_eq!(state.ends_held(), 0);
}

#[test]
fn negotiates_v1_or_returns_none() {
    let (handle, _rx) = ShutdownHandle::new();
    let state = HostState::for_test(handle);
    assert_eq!(state.negotiate_version(&["v1".to_string()]).as_deref(), Some("v1"));
    assert_eq!(state.negotiate_version(&["v9".to_string()]), None);
}

#[test]
fn a_hello_outliving_its_connection_leaves_no_lease() {
    let (handle, _rx) = ShutdownHandle::new();
    let state = HostState::for_test(handle);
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
        let state = HostState::for_test(handle);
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
        state.trigger_shutdown(false, "shutdown");
        drop(held);
        for waiter in waiters {
            assert!(!waiter.await.unwrap(), "round {round}: the slot was granted after shutdown started");
        }
    }
}

/// A release that comes the moment a hello gives up its lock. The count was published under that
/// lock, so a watcher sees that a client came and went.
#[test]
fn a_release_right_after_a_hello_still_shows_as_a_change() {
    let state = HostState::for_test(ShutdownHandle::new().0);
    let leases = state.leases();
    let conn = ConnectionId(1);
    state.open_conn(conn);
    state.begin_hello(conn).unwrap();
    let next = Arc::clone(&state);
    changed::AFTER.set(Some(Box::new(move || next.release_conn(conn))));

    state.lease_hello(conn, ClientKind::Cli).unwrap();

    assert_eq!(state.client_counts().total, 0, "the release did not run");
    assert!(leases.has_changed().unwrap(), "a client came and went unseen");
}
