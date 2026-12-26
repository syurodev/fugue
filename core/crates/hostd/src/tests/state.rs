use fugue_rpc::ErrorCode;

use super::*;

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
