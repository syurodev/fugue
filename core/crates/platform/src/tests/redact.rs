//! The secret wrapper, and the secret key pattern against vectors produced by the Go host
//! (`internal/platform/redact`, `TestVectorsForTheRustPortAreCurrent`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::redact::{secret_key, Secret, MASK};
use regex::Regex;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

#[derive(Deserialize)]
struct Vectors {
    mask: String,
    secret_key: BTreeMap<String, bool>,
    folded_letters: BTreeMap<char, char>,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../testdata/redact.json")).unwrap()
}

const VALUE: &str = "sk-live-0123456789";

#[test]
fn secret_keys_are_the_ones_the_go_host_masks() {
    let vectors = vectors();
    assert_eq!(MASK, vectors.mask);
    assert!(!vectors.secret_key.is_empty());
    for (key, want) in vectors.secret_key {
        assert_eq!(secret_key(&key), want, "{key:?}");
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
