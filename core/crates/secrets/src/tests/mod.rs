//! The detector against the spans the Go code finds (`testdata/vectors.json`).

use fugue_platform::redact::Secret;
use serde::Deserialize;

use crate::known::Automaton;
use crate::{find, mask, Detector, Finding, Kind, KnownValue};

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

/// U+0378 is unassigned: a Go host with newer tables may know such a character as a letter.
#[test]
fn a_key_with_a_character_unknown_here_is_still_a_key() {
    assert_eq!(find("TOKEN_\u{378}=abcdefgh1234").len(), 1);
}

/// The camel-case split turns `passWord` into `PASS_WORD`.
#[test]
fn a_name_counts_without_the_camel_case_split_too() {
    assert_eq!(find("passWord=abcdefgh1234").len(), 1);
}

/// Every end of a match, against a search value by value.
#[test]
fn the_automaton_finds_what_a_plain_search_finds() {
    let mut state = 7_u32;
    let mut next = move |below: u32| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) % below
    };
    let mut word = |len: u32| (0..len).map(|_| char::from(b'a' + u8::try_from(next(3)).unwrap())).collect::<String>();
    for round in 0..200 {
        let values: Vec<String> = (0..6).map(|i| word(1 + (round + i) % 9)).collect();
        let text = word(120);
        let mut found = Vec::new();
        let automaton = Automaton::new(values.iter().map(|v| (v.as_bytes(), Kind::Vault)).collect());
        automaton.find(&text, &mut |f| found.push((f.start, f.end)));
        let longest = |end: usize| values.iter().filter(|v| text[..end].ends_with(v.as_str())).map(String::len).max();
        let expected: Vec<_> = (1..=text.len()).filter_map(|end| longest(end).map(|len| (end - len, end))).collect();
        assert_eq!(found, expected, "{values:?} {text}");
    }
}

#[test]
fn a_known_value_byte_costs_at_most_sixteen_bytes() {
    let values: Vec<Vec<u8>> = (0..64_u32).map(|i| i.to_string().bytes().cycle().take(4096).collect()).collect();
    let total: usize = values.iter().map(Vec::len).sum();
    let automaton = Automaton::new(values.iter().map(|v| (v.as_slice(), Kind::Vault)).collect());
    assert!(automaton.heap_bytes() <= 16 * total, "{} for {total}", automaton.heap_bytes());
}
