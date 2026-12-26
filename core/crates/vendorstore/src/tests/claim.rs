//! The command claims: one per command, sealed, durable and removed with its session.

use fugue_platform::redact::Secret;

use super::*;
use crate::{refusal_of, Refusal};

const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const DIGEST: &[u8] = b"planted-command-digest-51c2";

#[tokio::test]
async fn a_command_is_claimed_once_across_sessions_and_restarts() {
    let dir = TempDir::new();
    let first = fixture(&dir).await;
    first.session("s").await;
    first.session("t").await;
    assert!(first.vendor.command_claim(KEY).await.unwrap().is_none());
    first.vendor.claim_command("s", KEY, DIGEST.to_vec()).await.unwrap();
    for session in ["s", "t"] {
        let again = first.vendor.claim_command(session, KEY, DIGEST.to_vec()).await.unwrap_err();
        assert_eq!(refusal_of(&again), Some(Refusal::CommandClaimed), "{session}");
    }
    let claim = first.vendor.command_claim(KEY).await.unwrap().unwrap();
    assert_eq!((claim.session_id.as_str(), claim.delivered), ("s", false));
    assert_eq!(claim.digest.reveal(), DIGEST);
    // Neither record is an event: the journal and its sequence are untouched.
    assert_eq!(first.vendor.snapshot("s").await.unwrap().last_sequence, 1);
    first.vendor.command_delivered("s", KEY).await.unwrap();
    first.shutdown().await;

    let second = open(dir.path(), Config::default()).await;
    let claim = second.vendor.command_claim(KEY).await.unwrap().unwrap();
    assert_eq!((claim.session_id.as_str(), claim.delivered), ("s", true));
    let database = std::fs::read(dir.path().join(fugue_storage::DB_FILE_NAME)).unwrap();
    assert!(!database.windows(DIGEST.len()).any(|window| window == DIGEST), "the digest is stored sealed");
    second.vendor.purge_session("s").await.unwrap();
    assert!(second.vendor.command_claim(KEY).await.unwrap().is_none());
    second.shutdown().await;
}

#[tokio::test]
async fn a_locked_vault_claims_nothing() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    fixture.vault.lock();
    let refused = fixture.vendor.claim_command("s", KEY, DIGEST.to_vec()).await.unwrap_err();
    assert_eq!(refusal_of(&refused), Some(Refusal::VaultLocked));
    fixture.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert!(fixture.vendor.command_claim(KEY).await.unwrap().is_none());
    assert!(fixture.vendor.claim_command("s", "not-a-key", DIGEST.to_vec()).await.is_err());
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_released_claim_can_be_made_again_also_released_while_locked() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let release = fixture.vendor.claim_command("s", KEY, DIGEST.to_vec()).await.unwrap();
    fixture.vault.lock();
    fixture.vendor.release_command(release).await.unwrap();
    fixture.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    let claim = fixture.vendor.command_claim(KEY).await.unwrap().unwrap();
    assert!(claim.released && !claim.delivered);
    assert_eq!(claim.digest.reveal(), DIGEST);
    // Once again, and only once until that one is released too.
    let second = fixture.vendor.claim_command("s", KEY, DIGEST.to_vec()).await.unwrap();
    assert!(!fixture.vendor.command_claim(KEY).await.unwrap().unwrap().released);
    let third = fixture.vendor.claim_command("s", KEY, DIGEST.to_vec()).await.unwrap_err();
    assert_eq!(refusal_of(&third), Some(Refusal::CommandClaimed));
    fixture.vendor.release_command(second).await.unwrap();
    fixture.vendor.claim_command("s", KEY, DIGEST.to_vec()).await.unwrap();
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_claim_pays_for_its_release_so_that_a_full_session_can_still_release_it() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    // Room for the digest and not for the release: nothing is claimed.
    assert_eq!(DIGEST.len(), 27);
    assert!(fixture.execute("UPDATE vendor_sessions SET payload_bytes=(1<<30)-27").await);
    let refused = fixture.vendor.claim_command("s", KEY, DIGEST.to_vec()).await.unwrap_err();
    assert_eq!(refusal_of(&refused), Some(Refusal::PayloadLimit));
    assert!(fixture.vendor.command_claim(KEY).await.unwrap().is_none());
    assert!(fixture.execute("UPDATE vendor_sessions SET payload_bytes=(1<<30)-1000").await);
    let release = fixture.vendor.claim_command("s", KEY, DIGEST.to_vec()).await.unwrap();
    assert!(fixture.execute("UPDATE vendor_sessions SET payload_bytes=1<<30").await);
    fixture.vendor.release_command(release).await.unwrap();
    assert!(fixture.vendor.command_claim(KEY).await.unwrap().unwrap().released);
    fixture.shutdown().await;
}
