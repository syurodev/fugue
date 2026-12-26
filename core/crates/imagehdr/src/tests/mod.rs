use base64::Engine;
use serde::Deserialize;

use super::*;

/// Written and checked by `TestVectorsForTheRustImagehdrPortAreCurrent` of `internal/imagehdr`.
const GO: &str = include_str!("../../testdata/vectors.json");

#[derive(Deserialize)]
struct Vector {
    name: String,
    raw: String,
    media: String,
    width: u32,
    height: u32,
    refusal: String,
}

#[test]
fn every_header_reads_as_the_go_host_reads_it() {
    let vectors: Vec<Vector> = serde_json::from_str(GO).unwrap();
    assert!(vectors.len() > 40);
    for vector in vectors {
        let raw = base64::engine::general_purpose::STANDARD.decode(&vector.raw).unwrap();
        let got = match inspect(&raw) {
            Ok(info) => (info.media.as_str(), info.width, info.height, ""),
            Err(Refusal::Unsupported) => ("", 0, 0, "unsupported"),
            Err(Refusal::TooLarge) => ("", 0, 0, "too_large"),
        };
        assert_eq!(got, (vector.media.as_str(), vector.width, vector.height, vector.refusal.as_str()), "{}", vector.name);
    }
}

#[test]
fn no_cut_or_changed_header_panics() {
    let vectors: Vec<Vector> = serde_json::from_str(GO).unwrap();
    for vector in vectors {
        let raw = base64::engine::general_purpose::STANDARD.decode(&vector.raw).unwrap();
        for end in 0..raw.len() {
            let _ = inspect(&raw[..end]);
            let mut changed = raw.clone();
            changed[end] ^= 0xff;
            let _ = inspect(&changed);
        }
    }
}
