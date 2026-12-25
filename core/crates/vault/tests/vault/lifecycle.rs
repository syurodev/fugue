use std::sync::{Arc, Mutex};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::ids::OsRandom;
use fugue_vault::{retry_after_seconds, State};

use crate::support::*;

#[tokio::test]
async fn every_process_start_is_locked() {
    let store = Store::cheap();
    vault_over(store.clone()).unlock(secret(PASSWORD)).await.unwrap();
    let restarted = vault_over(store);
    assert_eq!(state(&restarted), (State::Locked, 0));
    assert_eq!(code(restarted.seal_record(BINDING, b"x")), Code::FailedPrecondition);
    assert_eq!(code(restarted.open_record(BINDING, b"{}")), Code::FailedPrecondition);
}

#[tokio::test]
async fn an_unknown_store_state_stays_locked() {
    let store = Store::default();
    store.faults.lock().unwrap().load = Some(Code::Internal);
    let vault = vault_over(store);
    assert_eq!(state(&vault), (State::Locked, 0));
    assert_eq!(code(vault.seal_record(BINDING, b"x")), Code::FailedPrecondition);
    assert_eq!(code(vault.unlock(secret(PASSWORD)).await), Code::Internal);
    assert_eq!(code(vault.setup(secret(b"long enough")).await), Code::Internal);
}

#[tokio::test]
async fn a_new_install_needs_setup_and_the_recovery_key_reopens_it() {
    let store = Store::default();
    let vault = vault_over(store.clone());
    assert_eq!(state(&vault), (State::NotConfigured, 0));
    assert_eq!(code(vault.unlock(secret(PASSWORD)).await), Code::FailedPrecondition);
    assert_eq!(code(vault.setup(secret(b"7 bytes")).await), Code::InvalidArgument);
    assert_eq!(store.saved(), None);

    let recovery_key = vault.setup(secret(b"8 bytes!")).await.unwrap();
    assert_eq!(state(&vault), (State::Unlocked, 1));
    let sealed = vault.seal_record(BINDING, b"body").unwrap();
    assert_eq!(code(vault.setup(secret(b"another password")).await), Code::AlreadyExists);

    let restarted = vault_over(store);
    restarted.unlock_with_recovery(secret(recovery_key.reveal().as_bytes())).await.unwrap();
    assert_eq!(restarted.open_record(BINDING, &sealed).unwrap().reveal(), b"body");
}

#[tokio::test]
async fn a_refused_setup_leaves_the_vault_as_it_was() {
    let store = Store::default();
    let vault = vault_over(store.clone());
    store.faults.lock().unwrap().create = Some(Code::Internal);
    assert_eq!(code(vault.setup(secret(b"long enough")).await), Code::Internal);
    assert_eq!(state(&vault), (State::NotConfigured, 0));
}

#[tokio::test]
async fn setup_over_a_keyring_that_appeared_locks_and_never_replaces_it() {
    let store = Store::default();
    let vault = vault_over(store.clone());
    *store.keyring.lock().unwrap() = Some(records().keyring.into_bytes());
    assert_eq!(code(vault.setup(secret(b"long enough")).await), Code::AlreadyExists);
    assert_eq!(state(&vault), (State::Locked, 1));
    assert_eq!(store.saved(), Some(records().keyring.into_bytes()));
    vault.unlock(secret(PASSWORD)).await.unwrap();
}

#[tokio::test]
async fn a_wrong_secret_changes_nothing() {
    let vault = vault_over(Store::cheap());
    assert_eq!(code(vault.unlock(secret(b"wrong")).await), Code::PermissionDenied);
    assert_eq!(code(vault.unlock(secret(RECOVERY_KEY)).await), Code::PermissionDenied);
    assert_eq!(state(&vault), (State::Locked, 0));
    vault.unlock_with_recovery(secret(RECOVERY_KEY)).await.unwrap();
    assert_eq!(code(vault.unlock(secret(b"wrong")).await), Code::PermissionDenied);
    assert_eq!(state(&vault), (State::Unlocked, 1));
}

#[tokio::test]
async fn a_keyring_that_does_not_parse_is_internal() {
    let version_two = records().keyring.replacen("\"version\": 1", "\"version\": 2", 1);
    for stored in [b"not json".to_vec(), b"{}".to_vec(), version_two.into_bytes()] {
        let vault = vault_over(Store::holding(stored));
        assert_eq!(code(vault.unlock(secret(PASSWORD)).await), Code::Internal);
        assert_eq!(state(&vault), (State::Locked, 0));
    }
    let store = Store::cheap();
    let vault = vault_over(store.clone());
    *store.keyring.lock().unwrap() = None;
    assert_eq!(code(vault.unlock(secret(PASSWORD)).await), Code::NotFound);
}

#[tokio::test]
async fn failed_attempts_back_off_on_the_injected_clock() {
    let clock = clock();
    let vault = vault_with(Store::cheap(), Arc::new(OsRandom), clock.clone());
    for _ in 0..3 {
        assert_eq!(code(vault.unlock(secret(b"wrong")).await), Code::PermissionDenied);
    }
    let refused = vault.unlock(secret(PASSWORD)).await.unwrap_err();
    assert_eq!((refused.code(), retry_after_seconds(&refused)), (Code::VaultRateLimited, Some(2)));
    assert_eq!(vault.retry_after(), 2);

    clock.advance(Duration::from_millis(1500));
    assert_eq!(vault.retry_after(), 1);
    clock.advance(Duration::from_millis(500));
    assert_eq!(code(vault.unlock_with_recovery(secret(b"bad")).await), Code::PermissionDenied);
    assert_eq!(vault.retry_after(), 4);

    clock.advance(Duration::from_secs(4));
    vault.unlock(secret(PASSWORD)).await.unwrap();
    assert_eq!(vault.retry_after(), 0);
    // The count starts again.
    assert_eq!(code(vault.unlock(secret(b"wrong")).await), Code::PermissionDenied);
    assert_eq!(vault.retry_after(), 0);
}

#[tokio::test]
async fn subscribers_and_guards_see_every_change() {
    let vault = vault_over(Store::cheap());
    let mut events = vault.observe();
    assert_eq!(events.latest(), vault.snapshot());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = |name: &'static str| {
        let seen = seen.clone();
        move |snapshot: &fugue_vault::Snapshot| seen.lock().unwrap().push((name, snapshot.state))
    };
    let first = vault.register_lock_guard(log("first"));
    vault.register_lock_guard(log("second"));
    seen.lock().unwrap().clear();

    vault.unlock(secret(PASSWORD)).await.unwrap();
    assert!(events.changed().await);
    // A snapshot the subscriber keeps delays nothing.
    let kept = events.latest();
    assert_eq!(kept.state, State::Unlocked);
    vault.remove_lock_guard(first);
    vault.remove_lock_guard(first);
    vault.lock();
    vault.lock();
    assert!(events.changed().await);
    assert_eq!((events.latest().revision, state(&vault)), (2, (State::Locked, 2)));
    assert_eq!(*seen.lock().unwrap(), [("first", State::Unlocked), ("second", State::Unlocked), ("second", State::Locked)]);
    drop(vault);
    assert!(!events.changed().await);
}

#[tokio::test]
async fn a_panicking_guard_does_not_stop_a_lock() {
    let vault = unlocked().await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    vault.register_lock_guard(|snapshot| assert_ne!(snapshot.state, State::Locked));
    let log = seen.clone();
    vault.register_lock_guard(move |snapshot| log.lock().unwrap().push(snapshot.state));
    vault.lock();
    assert_eq!(*seen.lock().unwrap(), [State::Unlocked, State::Locked]);
    assert_eq!(state(&vault), (State::Locked, 2));
}

#[tokio::test]
async fn an_epoch_is_never_revived() {
    let vault = unlocked().await;
    let epoch = vault.snapshot();
    assert_eq!(vault.with_unlocked(&epoch, || Ok(1)).unwrap(), 1);
    let mut other = epoch.clone();
    other.incarnation.push('x');
    assert_eq!(code(vault.with_unlocked(&other, || Ok(()))), Code::FailedPrecondition);
    vault.lock();
    let locked = vault.snapshot();
    assert_eq!(code(vault.with_unlocked(&epoch, || Ok(()))), Code::FailedPrecondition);
    assert_eq!(code(vault.with_unlocked(&locked, || Ok(()))), Code::FailedPrecondition);
    vault.unlock(secret(PASSWORD)).await.unwrap();
    assert_eq!(code(vault.with_unlocked(&epoch, || Ok(()))), Code::FailedPrecondition);
}

#[tokio::test]
async fn errors_and_debug_output_carry_no_secret() {
    let vault = unlocked().await;
    let sealed = vault.seal_record(BINDING, b"the-secret-body").unwrap();
    let mut other = BINDING;
    other.record_id = "sess-2";
    let shown = [
        format!("{vault:?}"),
        format!("{:?}", vault.open_record(other, &sealed).unwrap_err()),
        format!("{:?}", vault.unlock(secret(b"the-wrong-password")).await.unwrap_err()),
        format!("{:?}", vault.open_record(BINDING, &sealed).unwrap()),
    ];
    for text in shown {
        for secret in ["the-secret-body", "the-wrong-password", "master-pw", "641d3674"] {
            assert!(!text.contains(secret), "{text}");
        }
    }
}

#[tokio::test]
async fn a_create_that_finds_a_keyring_locks() {
    let store = Store::default();
    let vault = vault_over(store.clone());
    store.faults.lock().unwrap().create = Some(Code::AlreadyExists);
    assert_eq!(code(vault.setup(secret(b"long enough")).await), Code::AlreadyExists);
    assert_eq!(state(&vault), (State::Locked, 1));
}

#[tokio::test]
async fn a_store_that_is_denied_is_not_a_wrong_secret() {
    let store = Store::default();
    let vault = vault_over(store.clone());
    store.faults.lock().unwrap().create = Some(Code::PermissionDenied);
    assert_eq!(code(vault.setup(secret(b"long enough")).await), Code::Internal);
    store.faults.lock().unwrap().load = Some(Code::PermissionDenied);
    assert_eq!(code(vault.setup(secret(b"long enough")).await), Code::Internal);

    let store = Store::cheap();
    let vault = vault_over(store.clone());
    store.faults.lock().unwrap().load = Some(Code::PermissionDenied);
    for _ in 0..4 {
        assert_eq!(code(vault.unlock(secret(PASSWORD)).await), Code::Internal);
    }
    assert_eq!(vault.retry_after(), 0);
}
