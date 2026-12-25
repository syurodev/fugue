use std::sync::Mutex;

use fugue_platform::errcode::Code;
use fugue_platform::ids::{OsRandom, Random, RandomError};
use fugue_platform::redact::Secret;
use fugue_vault::sealing::{
    exceeds_limit, generate_session_key, open_payload, seal_payload, unwrap_session_key, KeyCache, PayloadBinding, SessionKey,
};
use serde::Deserialize;

use crate::support::*;

#[derive(Deserialize)]
struct Payloads {
    key: String,
    payloads: Vec<PayloadVector>,
}

#[derive(Deserialize)]
struct PayloadVector {
    record_type: String,
    session_id: String,
    payload_id: String,
    kind: String,
    key_id: String,
    nonce: String,
    plaintext: String,
    sealed: String,
}

struct Nonce(Mutex<Vec<u8>>);

impl Random for Nonce {
    fn fill(&self, buf: &mut [u8]) -> Result<(), RandomError> {
        buf.copy_from_slice(&self.0.lock().unwrap());
        Ok(())
    }
}

#[test]
fn payloads_are_the_bytes_go_writes() {
    let vectors: Payloads = serde_json::from_str(include_str!("../../testdata/payloads.json")).unwrap();
    let key = hex(&vectors.key);
    for v in vectors.payloads {
        let binding = PayloadBinding {
            record_type: &v.record_type,
            session_id: &v.session_id,
            payload_id: &v.payload_id,
            kind: &v.kind,
            key_id: &v.key_id,
        };
        let sealed = seal_payload(&Nonce(Mutex::new(hex(&v.nonce))), binding, &key, v.plaintext.as_bytes()).unwrap();
        assert_eq!(String::from_utf8(sealed).unwrap(), v.sealed);
        assert_eq!(open_payload(binding, &key, v.sealed.as_bytes()).unwrap().reveal(), v.plaintext.as_bytes());
        let other = PayloadBinding { kind: "other", ..binding };
        assert_eq!(code(open_payload(other, &key, v.sealed.as_bytes())), Code::PermissionDenied);
        assert_eq!(code(open_payload(binding, &key, b"{}")), Code::InvalidArgument);
    }
}

#[tokio::test]
async fn session_keys_wrap_under_the_vault_and_need_it_unlocked() {
    let vault = unlocked().await;
    let (raw, wrapped) = generate_session_key(&vault, &OsRandom, "exec.session_key", "s", "v1").unwrap();
    assert_eq!((raw.reveal().len(), wrapped.key_id.as_str()), (32, "v1"));
    let opened = unwrap_session_key(&vault, "exec.session_key", "s", "v1", &wrapped.wrapped_key).unwrap();
    assert_eq!(opened.reveal(), raw.reveal());
    assert_eq!(code(unwrap_session_key(&vault, "exec.session_key", "other", "v1", &wrapped.wrapped_key)), Code::PermissionDenied);
    vault.lock();
    assert_eq!(code(unwrap_session_key(&vault, "exec.session_key", "s", "v1", &wrapped.wrapped_key)), Code::FailedPrecondition);
    assert_eq!(code(generate_session_key(&vault, &OsRandom, "exec.session_key", "s", "v1")), Code::FailedPrecondition);
}

fn key(byte: u8) -> Secret<Vec<u8>> {
    Secret::new(vec![byte; 32])
}

fn wrapper(wrapped: &str) -> SessionKey {
    SessionKey { key_id: "v1".to_owned(), wrapped_key: wrapped.into() }
}

fn pending(cache: &KeyCache) -> Option<Option<SessionKey>> {
    cache.prepared("s").map(|(_, pending)| pending)
}

#[test]
fn the_cache_reconciles_candidates() {
    let cache = KeyCache::new();
    assert!(cache.install("s", key(1), Some(wrapper("first"))));
    cache.committed("s", &wrapper("first"));
    assert_eq!(pending(&cache), Some(None));

    cache.install("s", key(1), Some(wrapper("second")));
    cache.committed("s", &wrapper("first"));
    assert_eq!(pending(&cache), None);

    cache.install("s", key(1), Some(wrapper("first")));
    cache.reject_candidate("s", &wrapper("second"));
    assert_eq!(pending(&cache), Some(Some(wrapper("first"))));
    cache.reject_candidate("s", &wrapper("first"));
    assert_eq!(pending(&cache), None);

    cache.install("s", key(1), Some(wrapper("first")));
    cache.committed("s", &SessionKey { key_id: "v2".to_owned(), ..wrapper("first") });
    assert_eq!(pending(&cache), None);

    cache.install("s", key(1), None);
    cache.clear();
    assert_eq!(pending(&cache), None);
}

#[test]
fn purge_barriers_block_until_they_end() {
    let cache = KeyCache::new();
    cache.install("s", key(1), None);
    cache.begin_purge("s");
    cache.begin_purge("s");
    cache.end_purge("s", false);
    assert!(cache.is_purged("s") && !cache.install("s", key(1), None));
    cache.end_purge("s", false);
    assert!(!cache.is_purged("s") && pending(&cache).is_none());

    // An end without a begin does not cancel out the next barrier.
    cache.end_purge("s", false);
    cache.begin_purge("s");
    assert!(cache.is_purged("s"));
    cache.end_purge("s", true);
    assert!(cache.is_purged("s") && !cache.install("s", key(1), None));
    cache.purge("t");
    assert!(cache.is_purged("t"));
}

#[tokio::test]
async fn a_key_read_before_a_lock_is_not_installed_after_it() {
    let vault = unlocked().await;
    let cache = std::sync::Arc::new(KeyCache::new());
    let dropped = cache.clone();
    vault.register_lock_guard(move |snapshot| {
        if snapshot.state != fugue_vault::State::Unlocked {
            dropped.clear();
        }
    });
    let epoch = vault.snapshot();
    let read = key(1);
    vault.lock();
    assert_eq!(code(vault.with_unlocked(&epoch, || Ok(cache.install("s", read, None)))), Code::FailedPrecondition);
    assert!(cache.prepared("s").is_none());
}

#[test]
fn limits_do_not_overflow() {
    assert!(!exceeds_limit(5, 5, 10));
    assert!(exceeds_limit(5, 6, 10));
    assert!(exceeds_limit(u64::MAX, 1, u64::MAX));
}

struct NoRandom;

impl Random for NoRandom {
    fn fill(&self, _: &mut [u8]) -> Result<(), RandomError> {
        Err(RandomError("no entropy".into()))
    }
}

#[tokio::test]
async fn a_locked_vault_refuses_a_session_key_before_asking_for_randomness() {
    let vault = unlocked().await;
    assert_eq!(code(generate_session_key(&vault, &NoRandom, "exec.session_key", "s", "v1")), Code::Internal);
    vault.lock();
    assert_eq!(code(generate_session_key(&vault, &NoRandom, "exec.session_key", "s", "v1")), Code::FailedPrecondition);
}
