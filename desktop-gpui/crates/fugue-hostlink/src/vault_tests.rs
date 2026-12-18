//! Tests of the vault wire values: redaction, overwriting, the failure code and the mapping of a secret's metadata.

use super::*;
use crate::pb::host::ErrorDetail;
use crate::HostError;

#[test]
fn nothing_that_holds_a_secret_prints_it() {
    let text = SecretText::new("passphrase-xyz".into());
    assert!(!format!("{text:?}").contains("passphrase"));
    let key = RecoveryKey::from_bytes(b"ABCD-EFGH-recovery".to_vec());
    assert!(!format!("{key:?}").contains("recovery"));
    let setup = pb::SetupRequest { passphrase: b"passphrase-xyz".to_vec() };
    let unlock = pb::UnlockRequest { passphrase: b"passphrase-xyz".to_vec() };
    let recover = pb::UnlockWithRecoveryRequest { recovery_key: b"passphrase-xyz".to_vec() };
    let answer = pb::SetupResponse { status: None, recovery_key: b"passphrase-xyz".to_vec() };
    let put = secrets_pb::PutSecretRequest { name: "API_TOKEN".into(), value: b"passphrase-xyz".to_vec(), ..Default::default() };
    for shown in [format!("{setup:?}"), format!("{unlock:?}"), format!("{recover:?}"), format!("{answer:?}"), format!("{put:?}")] {
        assert!(!shown.contains("passphrase"), "{shown}");
        assert!(!shown.contains("112"), "{shown}: no byte values either");
    }
    assert!(format!("{put:?}").contains("API_TOKEN"), "the name is not a secret");
    let new = NewSecret { scope: SecretScope::Global, scope_id: String::new(), name: "n".into(), description: String::new(), value: text };
    assert!(!format!("{new:?}").contains("passphrase"));
}

#[test]
fn the_guard_overwrites_the_secret_of_each_request_when_it_drops() {
    let mut setup = WipeOnDrop(pb::SetupRequest { passphrase: b"abc".to_vec() });
    setup.0.wipe();
    assert!(setup.0.passphrase.is_empty());
    let mut unlock = WipeOnDrop(pb::UnlockRequest { passphrase: b"abc".to_vec() });
    unlock.0.wipe();
    assert!(unlock.0.passphrase.is_empty());
    let mut recover = WipeOnDrop(pb::UnlockWithRecoveryRequest { recovery_key: b"abc".to_vec() });
    recover.0.wipe();
    assert!(recover.0.recovery_key.is_empty());
    let mut put = WipeOnDrop(secrets_pb::PutSecretRequest { value: b"abc".to_vec(), ..Default::default() });
    put.0.wipe();
    assert!(put.0.value.is_empty());
}

#[test]
fn secret_text_moves_into_the_request_bytes_untrimmed() {
    let text = SecretText::new("  pass phrase \n".into());
    assert!(!text.is_empty());
    assert_eq!(text.into_bytes(), b"  pass phrase \n");
    assert!(SecretText::new(String::new()).is_empty());
    let pieces = ["pass", "phr", "ase"];
    let built = SecretText::from_chunks(10, pieces.into_iter());
    assert_eq!(built.into_bytes(), b"passphrase");
    assert!(SecretText::new("abc".into()).matches(&SecretText::new("abc".into())));
    assert!(!SecretText::new("abc".into()).matches(&SecretText::new("abd".into())));
}

#[test]
fn a_recovery_key_is_the_text_of_the_bytes_and_bad_bytes_are_no_key() {
    assert_eq!(RecoveryKey::from_bytes(b"AAAA-BBBB".to_vec()).as_ref().map(RecoveryKey::as_str), Some("AAAA-BBBB"));
    assert!(RecoveryKey::from_bytes(Vec::new()).is_none());
    assert!(RecoveryKey::from_bytes(vec![0xff, 0xfe]).is_none());
}

#[test]
fn a_failure_is_the_public_code_then_the_connect_code_with_its_wait() {
    let limited = LinkError::Refused(Box::new(HostError {
        code: "resource_exhausted".into(),
        detail: Some(ErrorDetail { code: "vault.rate_limited".into(), retry_after_seconds: 30, ..Default::default() }),
    }));
    assert_eq!(VaultFailure::from(limited), VaultFailure { code: "vault.rate_limited".into(), retry_after_seconds: 30 });
    let plain = LinkError::Refused(Box::new(HostError { code: "invalid_argument".into(), detail: None }));
    assert_eq!(VaultFailure::from(plain), VaultFailure::code("invalid_argument"));
    assert_eq!(VaultFailure::from(LinkError::Unavailable), VaultFailure::code("unavailable"));
    assert_eq!(VaultFailure::from(LinkError::RequestTooLarge("x".into())).code, "request_too_large");
}

#[test]
fn a_status_and_a_secret_map_from_the_messages() {
    let status =
        VaultStatus::from(Some(pb::VaultStatus { state: "locked".into(), revision: 3, incarnation: "i".into(), retry_after_seconds: -4 }));
    assert_eq!((status.state.as_str(), status.revision, status.retry_after_seconds), ("locked", 3, 0));
    assert_eq!(VaultStatus::from(None), VaultStatus::default());
    let meta = secrets_pb::SecretMeta {
        secret_id: "s1".into(),
        scope_kind: secrets_pb::SecretScopeKind::Workspace as i32,
        scope_id: "w1".into(),
        name: "TOKEN".into(),
        description: "d".into(),
        created_at: None,
        updated_at: Some(prost_types::Timestamp { seconds: 10, nanos: 500_000_000 }),
    };
    let secret = Secret::from(meta);
    assert_eq!((secret.scope, secret.scope_id.as_str(), secret.updated_at_ms), (SecretScope::Workspace, "w1", 10_500));
    assert_eq!(Secret::from(secrets_pb::SecretMeta::default()).scope, SecretScope::Global);
}
