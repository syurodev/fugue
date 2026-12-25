//! The detector against the spans the Go code finds (`testdata/vectors.json`).

use fugue_platform::redact::Secret;
use serde::Deserialize;

use crate::{mask, Detector, Finding, Kind, KnownValue};

#[derive(Deserialize)]
struct Span {
    start: usize,
    end: usize,
    kind: String,
}

#[derive(Deserialize)]
struct Case {
    text: String,
    spans: Vec<Span>,
}

#[derive(Deserialize)]
struct Known {
    value: String,
    kind: String,
    key: String,
}

#[derive(Deserialize)]
struct Vectors {
    known: Vec<Known>,
    plain: Vec<Case>,
    with_known: Vec<Case>,
}

fn decode(encoded: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => u32::from(c - b'A'),
        b'a'..=b'z' => u32::from(c - b'a') + 26,
        b'0'..=b'9' => u32::from(c - b'0') + 52,
        b'+' => 62,
        _ => 63,
    };
    let (mut out, mut bits, mut held) = (Vec::new(), 0u32, 0);
    for c in encoded.bytes().filter(|&c| c != b'=') {
        bits = (bits << 6) | value(c);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    out
}

fn known(kind: &str) -> Option<Kind> {
    [Kind::Env, Kind::Credential, Kind::Vault].into_iter().find(|k| k.as_str() == kind)
}

fn check(detector: &Detector, cases: &[Case]) {
    assert!(cases.len() > 1000);
    for case in cases {
        let text = String::from_utf8(decode(&case.text)).unwrap();
        let got: Vec<(usize, usize, &str)> = detector.find(&text).iter().map(|f| (f.start, f.end, f.kind.as_str())).collect();
        // A known value that is not UTF-8 may match inside a character: Go keeps those byte
        // offsets, here the span grows to the whole character.
        let mut want: Vec<(usize, usize, &str)> = Vec::new();
        for s in &case.spans {
            let (mut start, mut end) = (s.start, s.end);
            while !text.is_char_boundary(start) {
                start -= 1;
            }
            while !text.is_char_boundary(end) {
                end += 1;
            }
            match want.last_mut() {
                Some(last) if start < last.1 => last.1 = last.1.max(end),
                _ => want.push((start, end, &s.kind)),
            }
        }
        assert_eq!(got, want, "{text:?}");
    }
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../testdata/vectors.json")).unwrap()
}

#[test]
fn patterns_and_assignments_match_the_go_spans() {
    check(&Detector::default(), &vectors().plain);
}

#[test]
fn known_values_match_the_go_spans() {
    let vectors = vectors();
    // A value of an unknown kind is left out here by its type.
    let values: Vec<KnownValue> = vectors
        .known
        .iter()
        .filter_map(|k| Some(KnownValue { value: Secret::new(decode(&k.value)), kind: known(&k.kind)?, key: k.key.clone() }))
        .collect();
    check(&Detector::new(&values), &vectors.with_known);
}

#[test]
fn masking_ignores_spans_that_do_not_fit_the_text() {
    let span = |start, end| Finding { start, end, kind: Kind::Vault };
    let spans = [span(2, 2), span(0, 10), span(0, 4), span(1, 5), span(5, 6)];
    assert_eq!(mask("abcdéfgh", &spans), "[secret:vault]éfgh");
}

#[test]
fn a_detector_prints_nothing_of_its_values() {
    let value = KnownValue { value: Secret::new(b"test-value-123".to_vec()), kind: Kind::Vault, key: String::new() };
    let detector = Detector::new(std::slice::from_ref(&value));
    assert_eq!(format!("{detector:?}"), "Detector");
    assert_eq!(detector.redact("a test-value-123 b"), "a [secret:vault] b");
}
