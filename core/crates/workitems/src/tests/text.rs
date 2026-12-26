//! The vectors of `internal/workitems/rust_parity_test.go`: the pure rules.

use std::time::UNIX_EPOCH;

use serde_json::{json, Value};

use crate::detect::is_bare_host;
use crate::{
    default_key_prefix, detect_keys, parse_browse_url, parse_transcript_snapshot, validate_jira_key, validate_key_prefix, KnownProjects,
    MatchKind,
};

fn vectors() -> Value {
    serde_json::from_str(include_str!("../../testdata/go_text.json")).unwrap()
}

fn cases<'a>(vectors: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    let list = vectors[name].as_array().unwrap();
    assert!(!list.is_empty());
    list.iter()
}

fn input(case: &Value) -> &str {
    case["in"].as_str().unwrap()
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().map_or_else(Vec::new, |list| list.iter().map(|s| s.as_str().unwrap().to_owned()).collect())
}

#[test]
fn keys_prefixes_and_hosts_are_judged_as_go_judges_them() {
    let vectors = vectors();
    for case in cases(&vectors, "prefixes") {
        assert_eq!(default_key_prefix(input(case)), case["out"].as_str().unwrap(), "{case}");
    }
    for case in cases(&vectors, "hosts") {
        assert_eq!(is_bare_host(input(case)), case["ok"].as_bool().unwrap(), "{case}");
    }
    for case in cases(&vectors, "jira_keys") {
        assert_eq!(validate_jira_key(input(case)).is_ok(), case["ok"].as_bool().unwrap(), "{case}");
    }
    for case in cases(&vectors, "key_prefixes") {
        assert_eq!(validate_key_prefix(input(case)).is_ok(), case["ok"].as_bool().unwrap(), "{case}");
    }
}

#[test]
fn browse_addresses_are_read_as_go_reads_them() {
    for case in cases(&vectors(), "browse") {
        let found = parse_browse_url(input(case));
        assert_eq!(found.is_some(), case["ok"].as_bool().unwrap(), "{case}");
        let (site, key) = found.unwrap_or_default();
        assert_eq!((site.as_str(), key.as_str()), (case["site"].as_str().unwrap(), case["key"].as_str().unwrap()), "{case}");
    }
}

#[test]
fn keys_are_found_in_text_as_go_finds_them() {
    for case in cases(&vectors(), "detect") {
        let projects = strings(&case["known"]);
        let mut known = KnownProjects::new(projects.iter().map(String::as_str));
        let found = detect_keys(case["text"].as_str().unwrap(), &mut known, &strings(&case["sites"]));
        let found: Vec<Value> = found
            .into_iter()
            .map(|m| {
                let kind = if m.kind == MatchKind::Url { "url" } else { "key" };
                json!({"key": m.key, "project": m.project, "site": m.site, "kind": kind})
            })
            .collect();
        assert_eq!(found, case["matches"].as_array().cloned().unwrap_or_default(), "{case}");
    }
}

#[test]
fn tool_outputs_are_parsed_as_go_parses_them() {
    for case in cases(&vectors(), "snapshots") {
        let parsed = parse_transcript_snapshot(case["output"].as_str().unwrap(), &strings(&case["configured"]), UNIX_EPOCH);
        assert_eq!(parsed.is_some(), case["ok"].as_bool().unwrap(), "{case}");
        let Some((key, snapshot)) = parsed else { continue };
        assert_eq!(key, case["key"].as_str().unwrap(), "{case}");
        let fields = if snapshot.fields.is_empty() { Value::Null } else { json!(snapshot.fields) };
        let view = json!({
            "status_name": snapshot.status_name, "status_category": snapshot.status_category.as_str(),
            "title": snapshot.title, "assignee": snapshot.assignee, "fields": fields,
        });
        assert_eq!(view, case["snapshot"], "{case}");
    }
}
