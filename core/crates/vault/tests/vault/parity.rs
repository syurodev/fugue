use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use fugue_platform::errcode::Code;
use fugue_platform::ids::{OsRandom, Random, RandomError};
use fugue_vault::{RecordBinding, MAX_RECORD_ENVELOPE_BYTES, MAX_RECORD_PLAINTEXT_BYTES};

use crate::support::*;

/// Hands out fixed bytes, then fails.
struct Fixed(Mutex<Vec<u8>>);

impl Random for Fixed {
    fn fill(&self, buf: &mut [u8]) -> Result<(), RandomError> {
        let mut left = self.0.lock().unwrap();
        if left.len() < buf.len() {
            return Err(RandomError("the stream ended".into()));
        }
        let taken: Vec<u8> = left.drain(..buf.len()).collect();
        buf.copy_from_slice(&taken);
        Ok(())
    }
}

#[tokio::test]
async fn the_original_record_and_the_records_go_writes_open_and_reproduce() {
    let vectors = records();
    let vault = unlocked().await;
    assert_eq!(vault.open_record(BINDING, vectors.golden.as_bytes()).unwrap().reveal(), b"vault record body");
    for vector in vectors.records {
        let binding = RecordBinding { record_type: &vector.record_type, record_id: &vector.record_id, key_id: &vector.key_id };
        let writer = vault_with(Store::cheap(), Arc::new(Fixed(Mutex::new(hex(&vector.nonce)))), clock());
        writer.unlock(secret(PASSWORD)).await.unwrap();
        let sealed = writer.seal_record(binding, vector.plaintext.as_bytes()).unwrap();
        assert_eq!(String::from_utf8(sealed).unwrap(), vector.sealed);
        assert_eq!(vault.open_record(binding, vector.sealed.as_bytes()).unwrap().reveal(), vector.plaintext.as_bytes());
    }
}

#[tokio::test]
async fn stored_records_are_refused_where_go_refuses_them() {
    let vault = unlocked().await;
    for vector in records().refusals {
        let answer = match vault.open_record(BINDING, &STANDARD.decode(&vector.input).unwrap()) {
            Ok(_) => "ok",
            Err(err) => err.code().as_str(),
        };
        assert_eq!(answer, vector.result, "{}", vector.name);
    }
}

#[tokio::test]
async fn record_bounds_and_bindings() {
    let vault = unlocked().await;
    let largest = vec![1; MAX_RECORD_PLAINTEXT_BYTES];
    let sealed = vault.seal_record(BINDING, &largest).unwrap();
    assert_eq!(vault.open_record(BINDING, &sealed).unwrap().reveal(), &largest);
    assert_eq!(code(vault.seal_record(BINDING, &vec![1; MAX_RECORD_PLAINTEXT_BYTES + 1])), Code::InvalidArgument);
    assert_eq!(code(vault.seal_record(BINDING, b"")), Code::InvalidArgument);

    let mut padded = vault.seal_record(BINDING, b"body").unwrap();
    padded.resize(MAX_RECORD_ENVELOPE_BYTES, b' ');
    vault.open_record(BINDING, &padded).unwrap();
    padded.push(b' ');
    assert_eq!(code(vault.open_record(BINDING, &padded)), Code::InvalidArgument);

    for incomplete in
        [RecordBinding { record_type: "", ..BINDING }, RecordBinding { record_id: "", ..BINDING }, RecordBinding { key_id: "", ..BINDING }]
    {
        assert_eq!(code(vault.seal_record(incomplete, b"body")), Code::InvalidArgument);
        assert_eq!(code(vault.open_record(incomplete, &padded)), Code::InvalidArgument);
    }
    for (name, binding) in
        [("type", RecordBinding { record_type: "other", ..BINDING }), ("id", RecordBinding { record_id: "sess-2", ..BINDING })]
    {
        assert_eq!(code(vault.open_record(binding, &sealed)), Code::PermissionDenied, "{name}");
    }
}

/// A body `seal_record` would refuse, sealed by someone who holds the data key.
#[tokio::test]
async fn an_oversize_body_sealed_elsewhere_is_refused() {
    let data_key = hex("641d3674a31222496001aed616f727dc434f785d851100bc4071498719b802c7");
    let associated_data =
        fugue_crypto::AssociatedData { record_type: BINDING.record_type, record_id: BINDING.record_id, key_id: BINDING.key_id };
    let body = vec![0; MAX_RECORD_PLAINTEXT_BYTES + 1];
    let sealed = fugue_crypto::seal(&OsRandom, &associated_data, &data_key, &body).unwrap().to_json().unwrap();
    assert_eq!(code(unlocked().await.open_record(BINDING, &sealed)), Code::InvalidArgument);
}

/// The keyring `setup` stores is, byte for byte, the one Go writes from the same random stream.
#[tokio::test]
async fn setup_stores_the_keyring_go_writes() {
    let crypto: serde_json::Value = serde_json::from_str(include_str!("../../../crypto/testdata/parity.json")).unwrap();
    let text = |value: &serde_json::Value| value.as_str().unwrap().to_owned();
    let store = Store::default();
    let stream = Arc::new(Fixed(Mutex::new(hex(&text(&crypto["stream"])))));
    let vault = vault_with(store.clone(), stream, clock());
    let recovery_key = vault.setup(secret(text(&crypto["keyring"]["phrase"]).as_bytes())).await.unwrap();
    assert_eq!(recovery_key.reveal(), &text(&crypto["keyring"]["recovery_key"]));
    assert_eq!(String::from_utf8(store.saved().unwrap()).unwrap(), text(&crypto["keyring"]["json"]));
}
