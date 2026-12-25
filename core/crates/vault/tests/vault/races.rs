//! Lock against setup and unlock in flight, held at a store call by a gate: no timing involved.

use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vault::{retry_after_seconds, State};

use crate::support::*;

#[tokio::test]
async fn a_lock_during_an_unlock_wins_and_does_not_wait_for_it() {
    let store = Store::cheap();
    let vault = vault_over(store.clone());
    let mut events = vault.observe();
    let mut held = store.gate_load();
    let running = tokio::spawn({
        let vault = vault.clone();
        async move { vault.unlock(secret(PASSWORD)).await }
    });
    held.entered.recv().await.unwrap();
    // On this thread, which would deadlock if lock waited for the unlock.
    vault.lock();
    drop(held);
    running.await.map_err(drop).unwrap().unwrap();
    assert_eq!(state(&vault), (State::Locked, 0));
    assert!(tokio::time::timeout(Duration::ZERO, events.changed()).await.is_err());
    assert_eq!(code(vault.seal_record(BINDING, b"x")), Code::FailedPrecondition);
    // A later unlock is not affected.
    vault.unlock(secret(PASSWORD)).await.unwrap();
    assert_eq!(state(&vault), (State::Unlocked, 1));
}

#[tokio::test]
async fn a_lock_during_setup_keeps_the_keyring_and_returns_the_recovery_key() {
    let store = Store::default();
    let vault = vault_over(store.clone());
    let mut held = store.gate_create();
    let running = tokio::spawn({
        let vault = vault.clone();
        async move { vault.setup(secret(b"long enough")).await }
    });
    held.entered.recv().await.unwrap();
    vault.lock();
    drop(held);
    let recovery_key = running.await.map_err(drop).unwrap().unwrap();
    assert_eq!(state(&vault), (State::Locked, 1));
    vault.unlock_with_recovery(secret(recovery_key.reveal().as_bytes())).await.unwrap();
}

#[tokio::test]
async fn a_second_attempt_is_refused_while_one_runs_even_if_its_caller_left() {
    let store = Store::cheap();
    let vault = vault_over(store.clone());
    for _ in 0..3 {
        let mut held = store.gate_load();
        let running = tokio::spawn({
            let vault = vault.clone();
            async move { vault.unlock(secret(b"wrong")).await }
        });
        held.entered.recv().await.unwrap();
        running.abort();
        assert!(running.await.is_err());
        let refused = vault.unlock(secret(PASSWORD)).await.unwrap_err();
        assert_eq!((refused.code(), retry_after_seconds(&refused)), (Code::VaultRateLimited, Some(1)));
        drop(held);
        *store.on_load.lock().unwrap() = None;
        // The abandoned attempt ends by itself. Once its slot is free an empty secret gets past
        // it, to be refused without deriving.
        loop {
            let probe = vault.unlock(secret(b"")).await.unwrap_err();
            if probe.code() == Code::InvalidArgument || vault.retry_after() > 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
    }
    // The three abandoned guesses count.
    assert_eq!(vault.retry_after(), 2);
}

#[tokio::test]
async fn shutdown_locks_refuses_new_work_and_drains_what_runs() {
    let store = Store::cheap();
    let vault = vault_over(store.clone());
    let mut held = store.gate_load();
    let running = tokio::spawn({
        let vault = vault.clone();
        async move { vault.unlock(secret(PASSWORD)).await }
    });
    held.entered.recv().await.unwrap();
    assert_eq!(code(vault.shutdown(Duration::ZERO).await), Code::DeadlineExceeded);
    drop(held);
    vault.shutdown(Duration::from_secs(60)).await.unwrap();
    running.await.map_err(drop).unwrap().unwrap();
    assert_eq!(state(&vault), (State::Locked, 0));
    assert_eq!(code(vault.unlock(secret(PASSWORD)).await), Code::Canceled);
}

#[tokio::test]
async fn a_lock_between_a_read_and_its_publication_refuses_the_result() {
    let vault = unlocked().await;
    let sealed = vault.seal_record(BINDING, b"body").unwrap();
    let epoch = vault.snapshot();
    let plaintext = vault.open_record(BINDING, &sealed).unwrap();
    vault.lock();
    assert_eq!(code(vault.with_unlocked(&epoch, || Ok(plaintext))), Code::FailedPrecondition);
}

#[tokio::test]
async fn a_lock_wins_over_an_unlock_still_queued_for_the_derive_slot() {
    let store = Store::cheap();
    let vault = vault_over(store.clone());
    let mut held = store.gate_load();
    // A setup holds the slot at its load.
    let setup = tokio::spawn({
        let vault = vault.clone();
        async move { vault.setup(secret(b"long enough")).await }
    });
    held.entered.recv().await.unwrap();
    let mut unlock = std::pin::pin!(vault.unlock(secret(PASSWORD)));
    // Polled once: it is now waiting for the slot.
    assert!(tokio::time::timeout(Duration::ZERO, unlock.as_mut()).await.is_err());
    vault.lock();
    drop(held);
    unlock.await.unwrap();
    assert_eq!(code(setup.await.map_err(drop).unwrap()), Code::AlreadyExists);
    assert_eq!(state(&vault), (State::Locked, 0));
}

#[tokio::test]
async fn a_setup_whose_caller_left_stores_nothing() {
    let store = Store::default();
    let vault = vault_over(store.clone());
    let mut held = store.gate_load();
    let running = tokio::spawn({
        let vault = vault.clone();
        async move { vault.setup(secret(b"long enough")).await }
    });
    held.entered.recv().await.unwrap();
    running.abort();
    assert!(running.await.is_err());
    drop(held);
    vault.shutdown(Duration::from_secs(60)).await.unwrap();
    assert_eq!(store.saved(), None);
    assert_eq!(state(&vault), (State::NotConfigured, 0));
}

#[tokio::test]
async fn shutdown_ends_the_wait_for_a_derive_slot_that_is_never_freed() {
    let store = Store::default();
    let vault = vault_over(store.clone());
    let mut held = store.gate_create();
    let running = tokio::spawn({
        let vault = vault.clone();
        async move { vault.setup(secret(b"long enough")).await }
    });
    held.entered.recv().await.unwrap();
    let mut setup = std::pin::pin!(vault.setup(secret(b"long enough")));
    let mut unlock = std::pin::pin!(vault.unlock(secret(PASSWORD)));
    // Polled once each: both are waiting.
    assert!(tokio::time::timeout(Duration::ZERO, setup.as_mut()).await.is_err());
    assert!(tokio::time::timeout(Duration::ZERO, unlock.as_mut()).await.is_err());
    assert_eq!(code(vault.shutdown(Duration::ZERO).await), Code::DeadlineExceeded);

    assert_eq!(code(tokio::time::timeout(Duration::ZERO, setup).await.unwrap()), Code::Canceled);
    assert_eq!(code(tokio::time::timeout(Duration::ZERO, unlock).await.unwrap()), Code::Canceled);
    let late = tokio::time::timeout(Duration::ZERO, vault.setup(secret(b"long enough")));
    assert_eq!(code(late.await.unwrap()), Code::Canceled);
    drop(held);
    running.await.map_err(drop).unwrap().unwrap();
}

#[tokio::test]
async fn an_attempt_after_shutdown_is_canceled_not_rate_limited() {
    let store = Store::cheap();
    let vault = vault_over(store.clone());
    let mut held = store.gate_load();
    let running = tokio::spawn({
        let vault = vault.clone();
        async move { vault.unlock(secret(PASSWORD)).await }
    });
    held.entered.recv().await.unwrap();
    assert_eq!(code(vault.shutdown(Duration::ZERO).await), Code::DeadlineExceeded);
    assert_eq!(code(vault.unlock(secret(PASSWORD)).await), Code::Canceled);
    drop(held);
    running.await.map_err(drop).unwrap().unwrap();
}
