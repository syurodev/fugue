//! Identifier format against vectors produced by the Go host (`internal/platform/ids`,
//! `TestVectorsForTheRustPortAreCurrent`), and the generators.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::clock::{Clock, FakeClock};
use crate::ids::{is_uuid, IdGenerator, OsRandom, Random, RandomError, Sequence, UuidV7};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vectors {
    uuid_v7: Vec<UuidVector>,
    is_uuid: BTreeMap<String, bool>,
}

#[derive(Deserialize)]
struct UuidVector {
    millis: i64,
    extra_nanos: u64,
    random: String,
    id: String,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../testdata/ids.json")).unwrap()
}

struct Fixed(Vec<u8>);

impl Random for Fixed {
    fn fill(&self, buf: &mut [u8]) -> Result<(), RandomError> {
        buf.copy_from_slice(&self.0);
        Ok(())
    }
}

struct Failing;

impl Random for Failing {
    fn fill(&self, _: &mut [u8]) -> Result<(), RandomError> {
        Err(RandomError("no entropy".into()))
    }
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn at(millis: i64, extra_nanos: u64) -> SystemTime {
    let whole = Duration::from_millis(millis.unsigned_abs());
    let base = if millis < 0 { UNIX_EPOCH - whole } else { UNIX_EPOCH + whole };
    base + Duration::from_nanos(extra_nanos)
}

#[test]
fn version_7_identifiers_match_the_go_host_byte_for_byte() {
    let cases = vectors().uuid_v7;
    assert!(!cases.is_empty());
    for case in cases {
        let ids = UuidV7::new(Arc::new(FakeClock::new(at(case.millis, case.extra_nanos))), Arc::new(Fixed(unhex(&case.random))));
        assert_eq!(ids.new_id().unwrap(), case.id, "millis {} + {} ns", case.millis, case.extra_nanos);
    }
}

#[test]
fn identifiers_sort_by_creation_time() {
    let clock = Arc::new(FakeClock::new(at(1_793_534_400_000, 0)));
    let ids = UuidV7::new(Arc::clone(&clock) as Arc<dyn Clock>, Arc::new(OsRandom));
    let mut made = Vec::new();
    for _ in 0..50 {
        made.push(ids.new_id().unwrap());
        clock.advance(Duration::from_millis(1));
    }
    assert!(made.iter().all(|id| is_uuid(id)));
    assert!(made.is_sorted());
}

#[test]
fn is_uuid_agrees_with_the_go_host() {
    let cases = vectors().is_uuid;
    assert!(!cases.is_empty());
    for (input, want) in cases {
        assert_eq!(is_uuid(&input), want, "{input:?}");
    }
}

#[test]
fn a_failing_random_source_fails_the_identifier() {
    let ids = UuidV7::new(Arc::new(FakeClock::new(UNIX_EPOCH)), Arc::new(Failing));
    assert_eq!(ids.new_id().unwrap_err().to_string(), "read random bytes: no entropy");
}

#[test]
fn the_operating_system_fills_the_whole_buffer() {
    let mut buf = [0u8; 32];
    OsRandom.fill(&mut buf).unwrap();
    assert_ne!(buf, [0u8; 32]);
}

#[test]
fn a_sequence_counts_from_one() {
    let ids = Sequence::new("run");
    let made: Vec<String> = (0..3).map(|_| ids.new_id().unwrap()).collect();
    assert_eq!(made, ["run-1", "run-2", "run-3"]);
}
