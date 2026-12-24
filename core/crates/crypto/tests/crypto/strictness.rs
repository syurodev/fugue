//! Stored bytes, edited: what Go refuses is refused with the same code. The names listed here are
//! the ones Go accepts and this crate refuses; each of them is a form no writer produces.

use fugue_crypto::{open, AssociatedData, Envelope, Keyring, MAX_ENVELOPE_JSON_BYTES, MAX_KEYRING_JSON_BYTES};
use fugue_platform::errcode::{Code, Error};

use crate::support::{base64, code, parity, test_key, DecodeVector};

const STRICTER_ENVELOPES: &[&str] = &[
    "unknown field",
    "unknown nested field",
    "duplicate field",
    "duplicate field, first wrong",
    "field name in another case",
    "field name with a long s",
    "field name with a Kelvin sign",
    "null after version",
    "nonce as numbers",
    "nonce with a newline",
    "set trailing bits",
    "invalid UTF-8 read as the key ID",
    "lone surrogate read as the key ID",
];

const STRICTER_KEYRINGS: &[&str] = &[
    "unknown field",
    "unknown kdf field",
    "unknown wrapped field",
    "duplicate field",
    "duplicate kdf",
    "field name in another case",
    "version 2",
    "version 0",
    "no version",
    "null recovery wrap",
    "no recovery half",
];

fn check(vectors: Vec<DecodeVector>, stricter: &[&str], read: impl Fn(&[u8], &str) -> Result<(), Error>) {
    for name in stricter {
        assert!(vectors.iter().any(|vector| vector.name == *name && vector.result == "ok"), "{name}: Go does not accept it");
    }
    for vector in vectors {
        let got = match read(&base64(&vector.input), vector.key_id.as_deref().unwrap_or("note-body")) {
            Ok(()) => "ok",
            Err(err) => err.code().as_str(),
        };
        let want = if stricter.contains(&vector.name.as_str()) { Code::InvalidArgument.as_str() } else { &vector.result };
        assert_eq!(got, want, "{}", vector.name);
    }
}

#[test]
fn stored_envelopes_are_refused_where_go_refuses_them() {
    check(parity().envelope, STRICTER_ENVELOPES, |input, key_id| {
        let ad = AssociatedData { record_type: "note", record_id: "record-1", key_id };
        open(&test_key(), &Envelope::from_json(input)?, &ad).map(drop)
    });
}

#[test]
fn stored_keyrings_are_refused_where_go_refuses_them() {
    check(parity().keyrings, STRICTER_KEYRINGS, |input, _| Keyring::from_json(input)?.unlock_with_password(b"master-pw").map(drop));
}

/// Go has no bound on the JSON itself.
#[test]
fn oversized_json_is_refused_before_it_is_parsed() {
    let envelope = br#"{"version":2,"algorithm":"xchacha20-poly1305","key_id":"k","nonce":"","ciphertext":""}"#;
    let keyring = parity().keyring.json;
    let padded = |json: &[u8], length: usize| [vec![b' '; length - json.len()], json.to_vec()].concat();

    assert!(Envelope::from_json(&padded(envelope, MAX_ENVELOPE_JSON_BYTES)).is_ok());
    assert_eq!(code(Envelope::from_json(&padded(envelope, MAX_ENVELOPE_JSON_BYTES + 1))), Code::InvalidArgument);
    assert!(Keyring::from_json(&padded(keyring.as_bytes(), MAX_KEYRING_JSON_BYTES)).is_ok());
    assert_eq!(code(Keyring::from_json(&padded(keyring.as_bytes(), MAX_KEYRING_JSON_BYTES + 1))), Code::InvalidArgument);
}

#[test]
fn a_parse_error_does_not_quote_the_input() {
    for input in [&br#"{"sk-secret":1}"#[..], br#"{"version":"sk-secret"}"#] {
        let error = Envelope::from_json(input).unwrap_err();
        assert!(!format!("{error} {error:?}").contains("sk-secret"), "{error}");
    }
}
