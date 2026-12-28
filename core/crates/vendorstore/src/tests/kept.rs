//! The bytes kept beside an item: in pieces, within the budget, only while unlocked, and gone with their session.

use std::sync::Arc;

use fugue_vault::sealing::MAX_PAYLOAD_PLAINTEXT_BYTES;

use super::*;
use crate::{refusal_of, Refusal};

const COUNT: &str = "SELECT CAST(COUNT(*) AS TEXT) FROM vendor_payloads WHERE kind='message_attachment'";
const KIND: &str = "message_attachment";

fn bytes(len: usize, seed: u8) -> Arc<Vec<u8>> {
    Arc::new((0..len).map(|at| (at % 251) as u8 ^ seed).collect())
}

#[tokio::test]
async fn a_file_is_kept_in_pieces_that_read_back_and_a_purge_removes_them() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let large = bytes(2 * MAX_PAYLOAD_PLAINTEXT_BYTES + 7, 1);
    let kept = fixture.vendor.keep_payloads("s", KIND, vec![Arc::clone(&large), bytes(3, 2)], u64::MAX).await.unwrap();
    assert_eq!(kept.iter().map(Vec::len).collect::<Vec<_>>(), [3, 1]);
    let mut read = Vec::new();
    for id in &kept[0] {
        read.extend_from_slice(fixture.vendor.open_payload("s", id).await.unwrap().reveal());
    }
    assert_eq!(read, *large);
    // Another session cannot open them.
    fixture.session("other").await;
    fixture.vendor.open_payload("other", &kept[0][0]).await.unwrap_err();
    fixture.vendor.purge_session("s").await.unwrap();
    assert_eq!(fixture.column(COUNT).await, ["0"]);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_file_over_the_budget_is_left_out_and_the_next_that_fits_is_kept() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let files = vec![bytes(60, 1), bytes(60, 2), bytes(40, 3)];
    let kept = fixture.vendor.keep_payloads("s", KIND, files, 100).await.unwrap();
    assert_eq!(kept.iter().map(Vec::len).collect::<Vec<_>>(), [1, 0, 1]);
    // The budget counts what the session holds already.
    let kept = fixture.vendor.keep_payloads("s", KIND, vec![bytes(1, 4)], 100).await.unwrap();
    assert!(kept[0].is_empty());
    assert_eq!(fixture.column(COUNT).await, ["2"]);
    fixture.shutdown().await;
}

#[tokio::test]
async fn nothing_is_kept_while_the_vault_is_locked_or_when_a_piece_cannot_be_written() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    fixture.vault.lock();
    let locked = fixture.vendor.keep_payloads("s", KIND, vec![bytes(5, 1)], u64::MAX).await.unwrap_err();
    assert_eq!(refusal_of(&locked), Some(Refusal::VaultLocked));
    fixture.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    // The second piece fails: the first goes with it.
    let fail = "CREATE TRIGGER fail_second BEFORE INSERT ON vendor_payloads WHEN NEW.size=7
        BEGIN SELECT RAISE(ABORT,'refused'); END";
    assert!(fixture.execute(fail).await);
    let files = vec![bytes(MAX_PAYLOAD_PLAINTEXT_BYTES + 7, 1)];
    fixture.vendor.keep_payloads("s", KIND, files, u64::MAX).await.unwrap_err();
    assert_eq!(fixture.column(COUNT).await, ["0"]);
    fixture.shutdown().await;
}
