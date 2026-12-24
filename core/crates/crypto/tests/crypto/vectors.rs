//! Byte identity: the same random stream gives the bytes Go wrote, and what Go wrote opens.

use fugue_crypto::{derive_key, open, seal, AssociatedData, Envelope, KdfParams, Keyring};

use crate::support::{base64, code, hex, parity, test_key, Stream};
use fugue_platform::errcode::Code;

const RECOVERY_KEY: &str = "f1EOZLClsIpLqjqSXEzBmuWpU72jIa5o";
const DATA_KEY: &str = "641d3674a31222496001aed616f727dc434f785d851100bc4071498719b802c7";

fn note() -> AssociatedData<'static> {
    AssociatedData { record_type: "note", record_id: "record-1", key_id: "note-body" }
}

#[test]
fn sealing_writes_the_bytes_go_writes() {
    for vector in parity().seal {
        let ad = AssociatedData { record_type: &vector.record_type, record_id: &vector.record_id, key_id: &vector.key_id };
        let plaintext = vec![vector.plaintext_byte; vector.plaintext_len];
        let envelope = seal(&Stream::new(), &ad, &test_key(), &plaintext).unwrap();
        let json = envelope.to_json().unwrap();
        assert_eq!(json.len(), vector.json_len, "{}", vector.name);
        assert!(json.ends_with(vector.json_tail.as_bytes()), "{}", vector.name);
        let read = Envelope::from_json(&json).unwrap();
        assert_eq!(read, envelope, "{}", vector.name);
        assert_eq!(read.plaintext_size().unwrap(), plaintext.len(), "{}", vector.name);
        assert!(open(&test_key(), &read, &ad).unwrap().reveal() == &plaintext, "{}", vector.name);
    }
}

#[test]
fn the_original_envelopes_open_and_reproduce() {
    for (plaintext, ciphertext) in [(&b"top secret"[..], "zn/g1ZA9JP8AJNLfAE529QCC/W81+EoBJPo="), (b"", "SwsRG2/JTCpiKIlDIxRqEA==")] {
        let envelope = seal(&Stream::new(), &note(), &test_key(), plaintext).unwrap();
        assert_eq!(envelope.nonce, base64("ZB02dKMSIklgAa7WFvcn3ENPeF2FEQC8"));
        assert_eq!(envelope.ciphertext, base64(ciphertext));
        assert_eq!(open(&test_key(), &envelope, &note()).unwrap().reveal(), plaintext);
    }
}

#[test]
fn derived_keys_match_the_original_vectors() {
    for (memory, iterations, parallelism, want) in [
        (32 * 1024, 2, 1, "46d762e6a720c7f3d7260a87b3c79f0d6c64cafcf21b75b4ce1b4b5e7c6b0446"),
        (64 * 1024, 3, 4, "078ee589f9ce0e7121d7e129f060e565b6d9aa3be37aa8e3f0a95f1655b24462"),
    ] {
        let params =
            KdfParams { algorithm: "argon2id".to_owned(), memory, iterations, parallelism, key_length: 32, salt: (0xa0..0xb0).collect() };
        assert_eq!(derive_key(b"correct horse", &params).unwrap().reveal(), &hex(want));
    }
}

#[test]
fn derived_keys_match_go_across_the_parameters() {
    for vector in parity().derive {
        let params = KdfParams::from(vector.params);
        assert_eq!(derive_key(&base64(&vector.input), &params).unwrap().reveal(), &hex(&vector.key), "{params:?}");
    }
}

#[test]
fn the_original_keyring_unlocks_and_reproduces() {
    let keyring = Keyring::from_json(parity().original_keyring.as_bytes()).unwrap();
    assert_eq!(keyring.unlock_with_password(b"master-pw").unwrap().reveal(), &hex(DATA_KEY));
    assert_eq!(keyring.unlock_with_recovery(RECOVERY_KEY.as_bytes()).unwrap().reveal(), &hex(DATA_KEY));

    let created = Keyring::create(&Stream::new(), b"master-pw").unwrap();
    assert_eq!(created.keyring, keyring);
    assert_eq!(created.recovery_key.reveal(), RECOVERY_KEY);
    assert_eq!(created.data_key.reveal(), &hex(DATA_KEY));
}

#[test]
fn creating_and_rewrapping_a_keyring_writes_the_bytes_go_writes() {
    let vector = parity().keyring;
    let mut created = Keyring::create(&Stream::new(), vector.phrase.as_bytes()).unwrap();
    assert_eq!(created.keyring.to_json().unwrap(), vector.json.as_bytes());
    assert_eq!(created.recovery_key.reveal(), &vector.recovery_key);
    assert_eq!(created.data_key.reveal(), &hex(&vector.data_key));

    let (old, new) = (vector.phrase.as_bytes(), vector.next_phrase.as_bytes());
    created.keyring.change_password(&Stream::new(), old, new).unwrap();
    assert_eq!(created.keyring.to_json().unwrap(), vector.changed_json.as_bytes());

    let read = Keyring::from_json(vector.changed_json.as_bytes()).unwrap();
    assert_eq!(code(read.unlock_with_password(old)), Code::PermissionDenied);
    assert_eq!(read.unlock_with_password(new).unwrap().reveal(), &hex(&vector.data_key));
    assert_eq!(read.unlock_with_recovery(vector.recovery_key.as_bytes()).unwrap().reveal(), &hex(&vector.data_key));
}
