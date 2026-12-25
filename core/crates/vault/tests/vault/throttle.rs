//! The backoff's edges, on a clock the test sets.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_platform::ids::OsRandom;

use crate::support::*;

async fn guess(vault: &fugue_vault::Vault) {
    assert_eq!(code(vault.unlock(secret(b"wrong")).await), Code::PermissionDenied);
}

async fn blocked() -> (Store, Arc<SetClock>, fugue_vault::Vault) {
    let (store, clock) = (Store::cheap(), SetClock::new());
    let vault = vault_with(store.clone(), Arc::new(OsRandom), clock.clone());
    for _ in 0..3 {
        guess(&vault).await;
    }
    assert_eq!(vault.retry_after(), 2);
    (store, clock, vault)
}

#[tokio::test]
async fn a_clock_set_back_restarts_the_delay_and_no_more() {
    let (_, clock, vault) = blocked().await;
    clock.forward(1);
    clock.back(3600);
    assert_eq!(vault.retry_after(), 2);
    clock.forward(2);
    assert_eq!(vault.retry_after(), 0);
}

#[tokio::test]
async fn a_clock_set_forward_ends_the_delay() {
    let (_, clock, vault) = blocked().await;
    clock.forward(3600);
    assert_eq!(vault.retry_after(), 0);
}

#[tokio::test]
async fn the_delay_doubles_up_to_a_minute() {
    let (_, clock, vault) = blocked().await;
    let mut delay = 2;
    for next in [4, 8, 16, 32, 60, 60] {
        clock.forward(delay);
        guess(&vault).await;
        delay = vault.retry_after();
        assert_eq!(delay, next);
    }
}

#[tokio::test]
async fn setup_clears_the_backoff() {
    let (store, _, vault) = blocked().await;
    *store.keyring.lock().unwrap() = None;
    vault.setup(secret(b"long enough")).await.unwrap();
    assert_eq!(vault.retry_after(), 0);
    // The count starts again too.
    guess(&vault).await;
    assert_eq!(vault.retry_after(), 0);
}
