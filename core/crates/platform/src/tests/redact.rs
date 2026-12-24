//! The secret wrapper, and the secret key pattern against vectors produced by the Go host
//! (`internal/platform/redact`, `TestVectorsForTheRustPortAreCurrent`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::redact::{sealed, secret_key, Buffer, Secret, EXTRA_NAMES, MASK, SECRET_KEY_PATTERN};
use regex::Regex;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

#[derive(Deserialize)]
struct Vectors {
    mask: String,
    pattern: String,
    secret_key: BTreeMap<String, bool>,
    folded_letters: BTreeMap<char, char>,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../testdata/redact.json")).unwrap()
}

const VALUE: &str = "sk-live-0123456789";

#[test]
fn secret_keys_are_the_go_hosts_and_the_extra_names() {
    let vectors = vectors();
    assert_eq!(MASK, vectors.mask);
    assert_eq!(SECRET_KEY_PATTERN, format!("{}|{EXTRA_NAMES}", vectors.pattern));
    assert!(!vectors.secret_key.is_empty());
    let extra = Regex::new(&format!("(?i){EXTRA_NAMES}")).unwrap();
    for (key, go) in vectors.secret_key {
        assert_eq!(secret_key(&key), go || extra.is_match(&key), "{key:?}");
    }
}

#[test]
fn the_extra_names_are_masked() {
    for key in [
        "api_key",
        "API-KEY",
        "api key",
        "api.key",
        "private_key",
        "Private-Key",
        "Authorization",
        "Set-Cookie",
        "bearer",
        "db_passwd",
        "recovery-key",
        "Recovery Key",
    ] {
        assert!(secret_key(key), "{key:?}");
    }
    for key in ["api__key", "private/key", "author", "cook", "bear"] {
        assert!(!secret_key(key), "{key:?}");
    }
}

/// The one place the two regex engines could differ: which other characters count as a letter of
/// the pattern when case is ignored. Every character is checked.
#[test]
fn case_folding_matches_the_go_engine_for_every_character() {
    let any_letter = Regex::new("(?i)^[a-z]$").unwrap();
    let letters: Vec<(char, Regex)> = ('a'..='z').map(|l| (l, Regex::new(&format!("(?i)^{l}$")).unwrap())).collect();
    let mut folded = BTreeMap::new();
    let mut utf8 = [0; 4];
    for c in '\u{80}'..=char::MAX {
        if !any_letter.is_match(c.encode_utf8(&mut utf8)) {
            continue;
        }
        for (letter, pattern) in &letters {
            if pattern.is_match(c.encode_utf8(&mut utf8)) {
                folded.insert(c, *letter);
            }
        }
    }
    assert_eq!(folded, vectors().folded_letters);
}

#[test]
fn a_secret_prints_only_the_mask() {
    #[derive(Debug)]
    #[allow(dead_code)]
    struct Holder {
        token: Secret,
        key: Secret<Vec<u8>>,
    }
    let holder = Holder { token: Secret::new(VALUE.to_owned()), key: Secret::new(VALUE.as_bytes().to_vec()) };
    assert_eq!(format!("{}", holder.token), MASK);
    assert_eq!(format!("{}", holder.key), MASK);
    assert_eq!(format!("{:?}", holder.token), MASK);
    assert_eq!(format!("{holder:?}"), format!("Holder {{ token: {MASK}, key: {MASK} }}"));
    assert!(!format!("{holder:#?}").contains("sk-live"));
}

#[test]
fn reveal_is_the_way_to_the_value() {
    assert_eq!(Secret::new(VALUE.to_owned()).reveal(), VALUE);
    assert!(!Secret::new(VALUE.to_owned()).is_empty());
    assert!(<Secret>::default().is_empty());
}

/// Records that it was zeroized.
struct Watched(Arc<AtomicBool>);

impl sealed::Sealed for Watched {}
impl Buffer for Watched {}

impl AsRef<[u8]> for Watched {
    fn as_ref(&self) -> &[u8] {
        &[]
    }
}

impl Zeroize for Watched {
    fn zeroize(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn dropping_a_secret_zeroizes_it() {
    let wiped = Arc::new(AtomicBool::new(false));
    let secret = Secret::new(Watched(Arc::clone(&wiped)));
    assert!(!wiped.load(Ordering::SeqCst));
    drop(secret);
    assert!(wiped.load(Ordering::SeqCst));
}

/// Fails to compile if an array, whose bytes would stay on the stack, ever becomes a buffer.
#[test]
fn an_array_is_not_a_secret_buffer() {
    trait Absent<Which> {
        fn check() {}
    }
    impl<T: ?Sized> Absent<()> for T {}
    struct IsBuffer;
    impl<T: ?Sized + Buffer> Absent<IsBuffer> for T {}

    <[u8; 32] as Absent<_>>::check();
}

#[test]
fn a_boxed_slice_is_a_secret_buffer() {
    let secret: Secret<Box<[u8]>> = Secret::new(VALUE.as_bytes().into());
    assert_eq!(secret.reveal().as_ref(), VALUE.as_bytes());
    assert!(!secret.is_empty());
}

/// Fails to compile if `Secret` ever gains `Serialize` or `PartialEq`: the call below would
/// then have two candidates.
#[test]
fn a_secret_cannot_be_serialized_or_compared() {
    trait Absent<Which> {
        fn check() {}
    }
    impl<T: ?Sized> Absent<()> for T {}
    struct Serializes;
    impl<T: ?Sized + Serialize> Absent<Serializes> for T {}
    struct Compares;
    impl<T: ?Sized + PartialEq> Absent<Compares> for T {}

    <Secret as Absent<_>>::check();
    <Secret<Vec<u8>> as Absent<_>>::check();
}
