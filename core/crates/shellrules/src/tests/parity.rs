//! Parity with `internal/shellrules` through `testdata/`: `parity.json` is what the Go rules
//! decided, `rust.json` what these decide: a record of their decisions, so that a change of one
//! is seen. `UPDATE_RUST_VECTORS=1` rewrites the second.

use serde::{Deserialize, Serialize};

use crate::{inspect, is_allowed, Options, Rule};

#[derive(Deserialize)]
struct Content {
    roots: Vec<String>,
    ask: Vec<String>,
    allow: Vec<String>,
    vectors: Vec<Vector>,
}

#[derive(Deserialize, Serialize)]
struct Vector {
    line: String,
    ask: bool,
    rule: String,
    allowed: bool,
    #[serde(default, skip_serializing)]
    exact: bool,
}

fn content() -> Content {
    serde_json::from_str(include_str!("../../testdata/parity.json")).unwrap_or_else(|err| panic!("parity.json: {err}"))
}

#[test]
fn never_looser_than_go_and_identical_on_plain_lines() {
    let go = content();
    assert!(go.vectors.len() > 3000);
    let options = Options { roots: &go.roots, shell_ask: &go.ask, shell_allow: &go.allow, ..Options::default() };
    let mut port = Vec::new();
    let (mut looser, mut differ, mut both_allowed) = (Vec::new(), Vec::new(), 0);
    for v in &go.vectors {
        let verdict = inspect(&v.line, &options);
        let allowed = is_allowed(&v.line, &options);
        let rule = verdict.rule.map_or("", Rule::as_str);
        if (v.ask && !verdict.ask) || (allowed && !v.allowed) {
            looser.push(v.line.clone());
        }
        if v.exact && (verdict.ask != v.ask || rule != v.rule || allowed != v.allowed) {
            differ.push(format!("{:?}: go {} {:?} {}, rust {} {rule:?} {allowed}", v.line, v.ask, v.rule, v.allowed, verdict.ask));
        }
        both_allowed += usize::from(allowed && v.allowed);
        port.push(Vector { line: v.line.clone(), ask: verdict.ask, rule: rule.to_owned(), allowed, exact: false });
    }
    assert!(looser.is_empty(), "looser than Go: {looser:#?}");
    assert!(differ.is_empty(), "differs on exact lines: {differ:#?}");
    // The comparison means nothing if the port allows nothing.
    assert!(both_allowed > 30, "{both_allowed}");

    let written = serde_json::to_string_pretty(&port).unwrap_or_else(|err| panic!("{err}")) + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/rust.json");
    if std::env::var_os("UPDATE_RUST_VECTORS").is_some() {
        std::fs::write(path, &written).unwrap_or_else(|err| panic!("{err}"));
    }
    let current = std::fs::read_to_string(path).unwrap_or_default();
    assert!(current == written, "rust.json is stale: run with UPDATE_RUST_VECTORS=1");
}

#[test]
fn tags_ask_as_in_go() {
    let go = content();
    for (tag, ask) in [("prod", true), ("stg", true), ("", true), ("dev", false)] {
        let options = Options { roots: &go.roots, target: "cluster", env_tag: tag, tags: Some(&super::Tags), ..Options::default() };
        let verdict = inspect("make build", &options);
        assert_eq!(verdict.rule == Some(Rule::EnvTag), ask, "{tag}");
        assert_eq!(is_allowed("make build", &Options { shell_allow: &go.allow, ..options }), !ask, "{tag}");
    }
    let unmapped = Options { target: "cluster", env_tag: "dev", ..Options::default() };
    assert!(inspect("make build", &unmapped).ask, "a target with no policy asks");
}
