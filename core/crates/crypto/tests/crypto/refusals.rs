//! What sealing, opening, unlocking and creating refuse.

use fugue_crypto::{
    derive_key, open, seal, AssociatedData, Envelope, Keyring, MAX_CIPHERTEXT_BYTES, MAX_ENVELOPE_JSON_BYTES, MAX_KEYRING_JSON_BYTES,
    MAX_KEY_ID_BYTES,
};
use fugue_platform::errcode::Code;
use fugue_platform::ids::OsRandom;

use crate::support::{code, parity, test_key, Stream};

const AD: AssociatedData<'static> = AssociatedData { record_type: "note", record_id: "record-1", key_id: "note-body" };

fn sealed(plaintext: &[u8]) -> Envelope {
    seal(&Stream::new(), &AD, &test_key(), plaintext).unwrap()
}

#[test]
fn a_wrong_key_identity_or_byte_fails_authentication() {
    let mut wrong = test_key();
    wrong[0] ^= 0xff;
    assert_eq!(code(open(&wrong, &sealed(b"secret"), &AD)), Code::PermissionDenied);

    for tamper in [|e: &mut Envelope| e.ciphertext[0] ^= 1, |e: &mut Envelope| e.nonce[0] ^= 1] {
        let mut envelope = sealed(b"secret");
        tamper(&mut envelope);
        assert_eq!(code(open(&test_key(), &envelope, &AD)), Code::PermissionDenied);
    }
    // Without the NUL separator "ab" + "c" and "a" + "bc" would authenticate alike.
    let first = AssociatedData { record_type: "ab", record_id: "c", key_id: "k" };
    let second = AssociatedData { record_type: "a", record_id: "bc", key_id: "k" };
    let envelope = seal(&Stream::new(), &first, &test_key(), b"secret").unwrap();
    assert_eq!(code(open(&test_key(), &envelope, &second)), Code::PermissionDenied);
}

#[test]
fn incomplete_or_ambiguous_identities_and_bad_keys_are_refused() {
    let envelope = sealed(b"secret");
    for (record_type, record_id, key_id) in
        [("", "r", "k"), ("t", "", "k"), ("t", "r", ""), ("t\0x", "r", "k"), ("t", "r\0x", "k"), ("t", "r", "k\0x")]
    {
        let ad = AssociatedData { record_type, record_id, key_id };
        assert_eq!(code(seal(&Stream::new(), &ad, &test_key(), b"secret")), Code::InvalidArgument);
        assert_eq!(code(open(&test_key(), &envelope, &ad)), Code::InvalidArgument);
    }
    for length in [0, 16, 31, 33, 64] {
        let key = vec![1; length];
        assert_eq!(code(seal(&Stream::new(), &AD, &key, b"secret")), Code::InvalidArgument);
        assert_eq!(code(open(&key, &envelope, &AD)), Code::InvalidArgument);
    }
}

#[test]
fn a_malformed_envelope_is_refused_without_a_panic() {
    for mutate in [
        |e: &mut Envelope| e.version = 1,
        |e: &mut Envelope| e.algorithm.clear(),
        |e: &mut Envelope| e.key_id.clear(),
        |e: &mut Envelope| e.key_id = "k".repeat(MAX_KEY_ID_BYTES + 1),
        |e: &mut Envelope| e.nonce.clear(),
        |e: &mut Envelope| e.nonce.push(0),
        |e: &mut Envelope| e.ciphertext.truncate(15),
        |e: &mut Envelope| e.ciphertext = vec![0; MAX_CIPHERTEXT_BYTES + 1],
    ] {
        let mut envelope = sealed(b"secret");
        mutate(&mut envelope);
        assert_eq!(code(envelope.plaintext_size()), Code::InvalidArgument);
        assert_eq!(code(open(&test_key(), &envelope, &AD)), Code::InvalidArgument);
    }
}

#[test]
fn what_could_not_be_read_back_is_not_sealed() {
    let too_large = vec![0; MAX_CIPHERTEXT_BYTES - 15];
    assert_eq!(code(seal(&Stream::new(), &AD, &test_key(), &too_large)), Code::InvalidArgument);
    let long = "k".repeat(MAX_KEY_ID_BYTES + 1);
    let ad = AssociatedData { key_id: &long, ..AD };
    assert_eq!(code(seal(&Stream::new(), &ad, &test_key(), b"secret")), Code::InvalidArgument);
}

#[test]
fn a_failing_random_source_is_internal_at_every_stage() {
    assert_eq!(code(seal(&Stream::limited(23), &AD, &test_key(), b"secret")), Code::Internal);
    // Read in order: data key 32, salt 16, nonce 24, recovery key 24, salt 16, nonce 24.
    for limit in [31, 47, 71, 95, 111, 135] {
        assert_eq!(code(Keyring::create(&Stream::limited(limit), b"master-pw")), Code::Internal, "{limit}");
    }
}

#[test]
fn a_keyring_refuses_wrong_or_empty_secrets_and_stays_as_it_was() {
    let vector = parity().keyring;
    let password = vector.phrase.as_bytes();
    let mut keyring = Keyring::from_json(vector.json.as_bytes()).unwrap();
    let before = keyring.clone();

    assert_eq!(code(keyring.unlock_with_password(b"")), Code::InvalidArgument);
    assert_eq!(code(keyring.unlock_with_recovery(b"")), Code::InvalidArgument);
    assert_eq!(code(keyring.unlock_with_recovery(password)), Code::PermissionDenied);
    assert_eq!(code(Keyring::create(&OsRandom, b"")), Code::InvalidArgument);
    assert_eq!(code(keyring.change_password(&OsRandom, password, b"")), Code::InvalidArgument);
    assert_eq!(code(keyring.change_password(&OsRandom, b"wrong-secret", b"next")), Code::PermissionDenied);
    assert_eq!(code(keyring.change_password(&Stream::limited(3), password, b"next")), Code::Internal);
    assert_eq!(keyring, before);

    // A wrong password and a tampered wrap read the same.
    let wrong = keyring.unlock_with_password(b"wrong-secret").unwrap_err();
    keyring.master_wrapped.ciphertext[0] ^= 1;
    let tampered = keyring.unlock_with_password(password).unwrap_err();
    assert_eq!(wrong.to_string(), tampered.to_string());
    assert!(!wrong.to_string().contains("wrong-secret"));
}

#[test]
fn a_data_key_of_another_length_is_refused() {
    let vector = parity().keyring;
    let mut keyring = Keyring::from_json(vector.json.as_bytes()).unwrap();
    let key = derive_key(vector.phrase.as_bytes(), &keyring.master_kdf).unwrap();
    let ad = AssociatedData { record_type: "keyring", record_id: "master", key_id: "dek" };
    keyring.master_wrapped = seal(&OsRandom, &ad, key.reveal(), &[1; 16]).unwrap();
    assert_eq!(code(keyring.unlock_with_password(vector.phrase.as_bytes())), Code::InvalidArgument);
}

/// The limits are stored-format rules: changing one is a decision, not a refactor.
#[test]
fn the_limits_are_the_recorded_ones() {
    assert_eq!(MAX_CIPHERTEXT_BYTES, 1_048_592);
    assert_eq!(MAX_KEY_ID_BYTES, 1024);
    assert_eq!(MAX_ENVELOPE_JSON_BYTES, 1_500_000);
    assert_eq!(MAX_KEYRING_JSON_BYTES, 16_384);
}

/// The fields are public, so the version is checked again where the keyring is used.
#[test]
fn a_keyring_of_another_version_does_not_unlock() {
    let vector = parity().keyring;
    let mut keyring = Keyring::from_json(vector.json.as_bytes()).unwrap();
    keyring.version = 9;
    let password = vector.phrase.as_bytes();
    assert_eq!(code(keyring.unlock_with_password(password)), Code::InvalidArgument);
    assert_eq!(code(keyring.unlock_with_recovery(vector.recovery_key.as_bytes())), Code::InvalidArgument);
    assert_eq!(code(keyring.change_password(&OsRandom, password, b"next")), Code::InvalidArgument);
}

#[test]
fn debug_prints_no_stored_bytes() {
    let created = Keyring::create(&Stream::new(), b"master-pw").unwrap();
    let keyring = &created.keyring;
    let printed = format!("{created:?} {created:#?} {keyring:?}");
    // A byte slice prints as a bracketed list; no field of these types may print one.
    assert!(!printed.replace("[redacted]", "").contains('['), "{printed}");
    for envelope in [&keyring.master_wrapped, &keyring.recovery_wrapped] {
        assert!(!printed.contains(&format!("{:?}", envelope.key_id)), "{printed}");
    }
    for shown in ["version: 1", "argon2id", "memory: 65536", "salt_len: 16", "nonce_len: 24", "ciphertext_len: 48"] {
        assert!(printed.contains(shown), "{shown}: {printed}");
    }
}

#[test]
fn secrets_do_not_print_and_fresh_randomness_differs() {
    let first = Keyring::create(&OsRandom, b"master-pw").unwrap();
    let second = Keyring::create(&OsRandom, b"master-pw").unwrap();
    assert!(first.data_key.reveal() != second.data_key.reveal());
    assert!(first.recovery_key.reveal() != second.recovery_key.reveal());
    assert!(first.keyring.master_kdf.salt != second.keyring.master_kdf.salt);
    assert_eq!(first.recovery_key.reveal().len(), 32);
    assert_eq!(first.data_key.reveal().len(), 32);

    let printed = format!("{first:?}");
    assert!(!printed.contains(first.recovery_key.reveal()));
    assert!(!printed.contains(&format!("{:?}", first.data_key.reveal())));
}
