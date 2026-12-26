//! Text and tool output made to be hostile. Where this port is stricter than Go, the vectors
//! cannot hold the case.

use std::time::UNIX_EPOCH;

use crate::{detect_keys, parse_transcript_snapshot, KnownProjects, MAX_DETECTED_KEYS, MAX_SNAPSHOT_INPUT_BYTES};

const STATUS: &str = r#""status":{"name":"n","statusCategory":{"key":"new"}}"#;

fn issue(extra: &str) -> String {
    format!(r#"{{"key":"AB-1","fields":{{"summary":"s",{STATUS}{extra}}}}}"#)
}

fn parsed(output: &str) -> bool {
    parse_transcript_snapshot(output, &[], UNIX_EPOCH).is_some()
}

#[test]
fn output_past_the_size_or_the_depth_is_not_read() {
    let plain = issue("");
    assert!(parsed(&plain));
    let padded = format!("{plain}{}", " ".repeat(MAX_SNAPSHOT_INPUT_BYTES - plain.len()));
    assert!(parsed(&padded));
    assert!(!parsed(&format!("{padded} ")));
    let nested = |depth: usize| issue(&format!(r#","deep":{}{}"#, "[".repeat(depth), "]".repeat(depth)));
    assert!(parsed(&nested(100)));
    assert!(!parsed(&nested(128)));
    assert!(!parsed(&"[".repeat(MAX_SNAPSHOT_INPUT_BYTES)));
}

#[test]
fn what_go_reads_loosely_is_refused_or_ignored() {
    // Half a surrogate pair, which Go replaces.
    assert!(!parsed(&issue(r#","x":"\ud800""#)));
    // Field names in another case, which Go matches.
    assert!(!parsed(&format!(r#"{{"Key":"AB-1","fields":{{"summary":"s",{STATUS}}}}}"#)));
}

#[test]
fn a_value_past_its_bound_is_left_out_or_refuses_the_snapshot() {
    let with = |title: usize, status: usize, assignee: usize| {
        let output = format!(
            r#"{{"key":"AB-1","fields":{{"summary":"{}","status":{{"name":"{}","statusCategory":{{"key":"new"}}}},"assignee":{{"displayName":"{}"}}}}}}"#,
            "t".repeat(title),
            "n".repeat(status),
            "a".repeat(assignee),
        );
        parse_transcript_snapshot(&output, &[], UNIX_EPOCH).map(|(_, snapshot)| snapshot.assignee.len())
    };
    assert_eq!(with(4096, 256, 1024), Some(1024));
    assert_eq!(with(1, 1, 1025), Some(0));
    assert_eq!(with(4097, 1, 1), None);
    assert_eq!(with(1, 257, 1), None);

    let names: Vec<String> = (0..40).map(|n| format!("f{n}")).chain(["long".into(), "l".repeat(257)]).collect();
    let ids: Vec<String> = names.iter().enumerate().map(|(at, name)| format!(r#""c{at}":"{name}""#)).collect();
    let values: Vec<String> = (0..42).map(|at| format!(r#","c{at}":"{}""#, "v".repeat(if at == 40 { 4097 } else { 1 }))).collect();
    let output = format!(r#"{{"key":"AB-1","names":{{{}}},"fields":{{"summary":"s",{STATUS}{}}}}}"#, ids.join(","), values.concat());
    let (_, snapshot) = parse_transcript_snapshot(&output, &names, UNIX_EPOCH).unwrap();
    assert_eq!(snapshot.fields.len(), 32);
    let (_, snapshot) = parse_transcript_snapshot(&output, &names[40..], UNIX_EPOCH).unwrap();
    assert!(snapshot.fields.is_empty());
}

#[test]
fn of_two_fields_with_one_name_the_larger_id_wins() {
    let output = format!(r#"{{"key":"AB-1","names":{{"b":"P","a":"P "}},"fields":{{"summary":"s",{STATUS},"a":1,"b":2}}}}"#);
    let (_, snapshot) = parse_transcript_snapshot(&output, &["P".into()], UNIX_EPOCH).unwrap();
    assert_eq!(snapshot.fields["P"], "2");
}

#[test]
fn one_text_gives_a_bounded_number_of_keys() {
    let sites = ["a.example".to_owned()];
    let text = "AB-1 https://a.example/browse/CD-2 ".repeat(40_000);
    let mut known = KnownProjects::new(["AB"]);
    assert_eq!(detect_keys(&text, &mut known, &sites).len(), MAX_DETECTED_KEYS);
    assert!(known.has("CD"));
    let bare = "AB-1 ".repeat(MAX_DETECTED_KEYS + 1);
    assert_eq!(detect_keys(&bare, &mut known, &sites).len(), MAX_DETECTED_KEYS);
}
