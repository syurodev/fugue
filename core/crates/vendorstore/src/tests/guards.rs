//! What a read or an append still refuses when the vault, a purge or a stored value misbehaves.

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use fugue_platform::clock::{FakeClock, SystemClock};
use fugue_platform::errcode::Code;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_storage::{db_error, Store};

use super::*;
use crate::{refusal_of, Refusal};

/// A session holding one sealed payload; returns its ID.
async fn payload_of(fixture: &Fixture, session: &str, body: &[u8]) -> String {
    fixture.session(session).await;
    fixture.vendor.append(session, 1, sealed(body)).await.unwrap();
    fixture.vendor.events_since(session, 1, 1).await.unwrap().remove(0).payload_id
}

#[tokio::test]
async fn a_lock_during_a_payload_read_is_reported_as_the_lock() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    let id = payload_of(&fixture, "a", b"secret").await;
    let vault = fixture.vault.clone();
    fixture.vendor.context.probe.set_key_hook(move || vault.lock());
    let refused = fixture.vendor.open_payload("a", &id).await.unwrap_err();
    assert_eq!((refused.code(), refusal_of(&refused)), (Code::Unavailable, Some(Refusal::VaultLocked)));
    fixture.shutdown().await;
}

/// The vault is unlocked again by the time the plaintext is ready, but not in the epoch the read
/// started in. The keyring lives in a second store: an unlock cannot read the one whose thread
/// the hook runs on.
#[tokio::test]
async fn a_payload_is_released_only_in_the_epoch_the_read_started_in() {
    let (dir, keys) = (TempDir::new(), TempDir::new());
    let keyring = open(keys.path(), Config::default()).await;
    let store = Arc::new(Store::open(dir.path(), &SystemClock, &Sequence::new("host")).unwrap());
    let vault = keyring.vault.clone();
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH));
    let vendor = VendorStore::new(Arc::clone(&store), vault.clone(), clock, Arc::new(OsRandom), Config::default()).unwrap();
    let fixture = Fixture { vendor: Arc::new(vendor), store, vault: vault.clone() };
    let id = payload_of(&fixture, "a", b"secret").await;
    let once = AtomicBool::new(true);
    fixture.vendor.context.probe.set_key_hook(move || {
        if once.swap(false, Ordering::SeqCst) {
            vault.lock();
            let vault = vault.clone();
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
                runtime.block_on(vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec()))).unwrap();
            })
            .join()
            .unwrap();
        }
    });
    let refused = fixture.vendor.open_payload("a", &id).await.unwrap_err();
    assert_eq!(refusal_of(&refused), Some(Refusal::VaultLocked));
    assert_eq!(fixture.vendor.open_payload("a", &id).await.unwrap().reveal(), b"secret");
    fixture.vendor.close(DEADLINE).await.unwrap();
    fixture.store.close(DEADLINE).await.unwrap();
    keyring.shutdown().await;
}

/// The purge's COMMIT fails, so whether it happened is unknown and only the barrier in memory
/// refuses the session: its rows are all still there.
#[tokio::test]
async fn a_purge_whose_commit_fails_leaves_the_session_refused() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    let id = payload_of(&fixture, "a", b"secret").await;
    assert!(
        fixture
            .execute(
                "CREATE TABLE test_parent(id INTEGER PRIMARY KEY);
                 CREATE TABLE test_child(p INTEGER REFERENCES test_parent(id) DEFERRABLE INITIALLY DEFERRED);
                 CREATE TRIGGER test_commit AFTER INSERT ON vendor_purges BEGIN INSERT INTO test_child VALUES (1); END",
            )
            .await
    );
    assert!(fixture.vendor.purge_session("a").await.is_err());
    assert_eq!(fixture.column("SELECT session_id FROM vendor_purges").await, Vec::<String>::new());
    assert_eq!(fixture.column("SELECT session_id FROM vendor_payloads").await, ["a"]);
    let appended = fixture.vendor.append("a", 2, plain()).await.unwrap_err();
    assert_eq!(refusal_of(&appended), Some(Refusal::Purged));
    let read = fixture.vendor.open_payload("a", &id).await.unwrap_err();
    assert_eq!(refusal_of(&read), Some(Refusal::Purged));
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_purge_overwrites_the_sealed_bytes_in_the_file() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    payload_of(&fixture, "a", &[7; 512]).await;
    let envelope = fixture
        .store
        .call(|conn| {
            conn.query_row("SELECT envelope FROM vendor_payloads", [], |row| row.get::<_, Vec<u8>>(0)).map_err(|err| db_error("read", err))
        })
        .await
        .unwrap();
    let present = || {
        let database = fs::read(dir.path().join(fugue_storage::DB_FILE_NAME)).unwrap();
        database.windows(envelope.len()).any(|window| window == envelope)
    };
    assert!(present());
    fixture.vendor.purge_session("a").await.unwrap();
    assert!(!present());
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_stored_value_that_does_not_decode_is_not_quoted() {
    const PLANTED: &str = "planted-stored-value";
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    fixture.vendor.append_batch("a", 1, vec![turn("t"), item("i", "plan", ItemMetadata::default())]).await.unwrap();
    assert!(
        fixture
            .execute(
                "DROP TRIGGER vendor_events_no_update; DROP TRIGGER vendor_items_advance;
                 UPDATE vendor_events SET metadata='{\"ItemRevision\":\"planted-stored-value\"}';
                 UPDATE vendor_transcript_items SET metadata='{\"step_count\":\"planted-stored-value\"}'",
            )
            .await
    );
    let events = fixture.vendor.events_since("a", 1, 10).await.unwrap_err();
    let items = fixture.vendor.stored_item("a", "i").await.unwrap_err();
    for err in [events, items] {
        let text = format!("{err} {err:?}");
        assert!(text.contains("stored metadata is not valid") && !text.contains(PLANTED), "{text}");
    }
    fixture.shutdown().await;
}
