use std::sync::{Arc, PoisonError};

use super::{start, value, Fixture};
use crate::Redactor;

const TEXT: &str = "see stored-value-42 and one-time-value";

async fn over_a_stored_value() -> (Fixture, Redactor) {
    let f = Fixture::unlocked().await;
    f.put("api", "stored-value-42").await;
    let redactor = Redactor::new(f.secrets.clone());
    (f, redactor)
}

fn masked(redactor: &Redactor, secret: &str) -> bool {
    !redactor.redact(secret).contains(secret)
}

#[tokio::test]
async fn the_redactor_masks_stored_values_until_the_vault_locks() {
    let (f, redactor) = over_a_stored_value().await;
    assert_eq!(redactor.redact(TEXT), TEXT);
    redactor.rebuild().await.unwrap();
    redactor.add_ephemeral(value("one-time-value"));
    assert!(masked(&redactor, "stored-value-42") && masked(&redactor, "one-time-value"));

    let generation = redactor.generation();
    f.vault.lock();
    // Inside the lock call, with no rebuild.
    assert_eq!(redactor.redact(TEXT), TEXT);
    assert!(redactor.generation() > generation);
    redactor.rebuild().await.unwrap();
    assert_eq!(redactor.redact(TEXT), TEXT);
    f.unlock().await;
    redactor.rebuild().await.unwrap();
    assert!(masked(&redactor, "stored-value-42") && !masked(&redactor, "one-time-value"));
}

#[tokio::test]
async fn a_one_time_value_is_masked_at_once_while_locked() {
    let f = Fixture::locked(true).await;
    let redactor = Redactor::new(f.secrets.clone());
    let generation = redactor.generation();
    redactor.add_ephemeral(value("typed-answer-1"));
    assert!(masked(&redactor, "typed-answer-1"));
    assert!(redactor.generation() > generation);
    // An unlock and a rebuild keep it.
    f.unlock().await;
    redactor.rebuild().await.unwrap();
    assert!(masked(&redactor, "typed-answer-1"));
    f.vault.lock();
    assert!(!masked(&redactor, "typed-answer-1"));
}

/// `count` values of one width, so that none is part of another.
fn add_others(redactor: &Redactor, from: usize, count: usize) {
    for i in from..from + count {
        redactor.add_ephemeral(value(&format!("other-value-{i:04}")));
    }
}

#[tokio::test]
async fn a_repeated_one_time_value_takes_no_second_place() {
    let f = Fixture::locked(true).await;
    let redactor = Redactor::new(f.secrets.clone());
    redactor.add_ephemeral(value("first-answer"));
    redactor.add_ephemeral(value("typed-again"));
    let generation = redactor.generation();
    // As many times as there are places.
    for _ in 0..256 {
        redactor.add_ephemeral(value("typed-again"));
    }
    assert!(masked(&redactor, "first-answer") && masked(&redactor, "typed-again"));
    // Nothing was rebuilt.
    assert_eq!(redactor.generation(), generation);
}

#[tokio::test]
async fn a_repeated_one_time_value_becomes_the_newest() {
    let f = Fixture::locked(true).await;
    let redactor = Redactor::new(f.secrets.clone());
    redactor.add_ephemeral(value("oldest-answer"));
    redactor.add_ephemeral(value("typed-again"));
    add_others(&redactor, 0, 254);
    redactor.add_ephemeral(value("typed-again"));
    // The repeat pushed nothing out of the full list.
    assert!(masked(&redactor, "oldest-answer"));
    // Without the repeat the second of these would have pushed it out.
    add_others(&redactor, 254, 255);
    assert!(masked(&redactor, "typed-again") && !masked(&redactor, "oldest-answer"));
    add_others(&redactor, 509, 1);
    assert!(!masked(&redactor, "typed-again"));
}

#[tokio::test]
async fn a_lock_forgets_a_repeated_one_time_value() {
    let f = Fixture::locked(true).await;
    let redactor = Redactor::new(f.secrets.clone());
    f.unlock().await;
    redactor.add_ephemeral(value("typed-again"));
    redactor.add_ephemeral(value("typed-again"));
    f.vault.lock();
    assert!(!masked(&redactor, "typed-again"));
    // Given again it is new, not a repeat of one the detector no longer holds.
    redactor.add_ephemeral(value("typed-again"));
    assert!(masked(&redactor, "typed-again"));
}

#[tokio::test]
async fn a_stored_and_a_one_time_value_that_overlap_are_masked_whole() {
    let (_f, redactor) = over_a_stored_value().await;
    redactor.rebuild().await.unwrap();
    redactor.add_ephemeral(value("value-42-and-more"));
    assert_eq!(redactor.redact("a stored-value-42-and-more b"), "a [secret:vault] b");
}

#[tokio::test]
async fn a_row_that_does_not_open_leaves_the_others_masked() {
    let (f, redactor) = over_a_stored_value().await;
    f.put("bad", "another-value-7").await;
    f.run("UPDATE secret_records SET sealed_value = x'00' WHERE name = 'bad'").await;
    assert!(redactor.rebuild().await.is_err());
    assert!(masked(&redactor, "stored-value-42"));
}

#[tokio::test]
async fn a_rebuild_installs_nothing_read_before_a_lock() {
    let (f, redactor) = over_a_stored_value().await;
    let release = f.hold_storage().await;
    let mut rebuild = Box::pin(redactor.rebuild());
    assert!(!start(rebuild.as_mut()).await);
    f.vault.lock();
    f.unlock().await;
    release.send(()).unwrap();
    rebuild.await.unwrap();
    assert!(!masked(&redactor, "stored-value-42"));
}

/// Building under the vault's lock would hang here.
#[tokio::test]
async fn a_lock_does_not_wait_for_a_detector_being_built() {
    let (f, redactor) = over_a_stored_value().await;
    let vault = f.vault.clone();
    *redactor.building.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(move || vault.lock()));
    redactor.rebuild().await.unwrap();
    assert!(!masked(&redactor, "stored-value-42"));
}

#[tokio::test]
async fn the_redactor_task_rebuilds_at_each_unlock() {
    let f = Fixture::locked(true).await;
    let redactor = Arc::new(Redactor::new(f.secrets.clone()));
    let cancel = tokio_util::sync::CancellationToken::new();
    let task = {
        let (redactor, cancel) = (Arc::clone(&redactor), cancel.clone());
        tokio::spawn(async move { redactor.run(cancel, |_| {}).await })
    };
    f.unlock().await;
    f.put("api", "stored-value-42").await;
    f.vault.lock();
    let before = redactor.generation();
    f.unlock().await;
    while redactor.generation() == before {
        tokio::task::yield_now().await;
    }
    assert!(masked(&redactor, "stored-value-42"));
    cancel.cancel();
    task.await.unwrap();
}
