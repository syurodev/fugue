//! The vectors of the Go package: `internal/workspace/rust_parity_test.go` writes them.

use serde::Deserialize;

use crate::config::{self, glob, EnvTagRule, Patch, PatchValue, Tier};
use crate::files::internals::{decode_editable, encode_editable, query_tokens, score_path, IgnoreStack};

#[derive(Deserialize)]
struct Vectors {
    glob: Vec<Glob>,
    secret: Vec<Secret>,
    ignore: Vec<Ignore>,
    score: Vec<Score>,
    language: Vec<(String, String)>,
    format: Vec<Format>,
    config: Vec<Config>,
    patch: Vec<PatchCase>,
    written: Vec<Written>,
}

#[derive(Deserialize)]
struct Written {
    name: String,
    #[serde(default)]
    roots: Vec<WrittenRoot>,
    out: String,
}

#[derive(Deserialize)]
struct WrittenRoot {
    name: String,
    path: String,
    access: String,
}

#[derive(Deserialize)]
struct Glob {
    pattern: String,
    name: String,
    #[serde(rename = "match")]
    matches: bool,
    bad: bool,
}

#[derive(Deserialize)]
struct Secret {
    text: String,
    found: bool,
}

#[derive(Deserialize)]
struct Ignore {
    rules: String,
    path: String,
    dir: bool,
    ignored: bool,
}

#[derive(Deserialize)]
struct Score {
    query: String,
    path: String,
    score: i64,
    #[serde(rename = "match")]
    matches: bool,
}

#[derive(Deserialize)]
struct Format {
    raw: String,
    text: String,
    ending: String,
    bom: bool,
    #[serde(rename = "final")]
    final_newline: bool,
    edited: String,
}

#[derive(Deserialize)]
struct Config {
    tier: u8,
    toml: String,
    valid: bool,
    #[serde(default)]
    key: String,
    #[serde(default)]
    line: u32,
    #[serde(default)]
    column: u32,
}

#[derive(Deserialize)]
struct PatchCase {
    toml: String,
    patches: Option<Vec<PatchInput>>,
    out: String,
    ok: bool,
}

#[derive(Deserialize)]
struct PatchInput {
    key: String,
    kind: String,
    value: Option<serde_json::Value>,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../testdata/parity.json")).unwrap()
}

#[test]
fn patterns_match_as_in_go() {
    for v in vectors().glob {
        assert_eq!(glob::is_valid(&v.pattern), !v.bad, "{:?}", v.pattern);
        assert_eq!(glob::matches(&v.pattern, &v.name) == Some(true), v.matches, "{:?} {:?}", v.pattern, v.name);
    }
}

#[test]
fn secrets_are_found_where_go_finds_them() {
    for v in vectors().secret {
        assert_eq!(config::contains_secret(&v.text), v.found, "{:?}", v.text);
    }
}

#[test]
fn ignore_rules_ranking_names_and_formats_agree() {
    let vectors = vectors();
    let tmp = super::TempDir::new();
    for v in vectors.ignore {
        tmp.file(".gitignore", &v.rules);
        let dir = crate::fsys::open_dir(&tmp.0).unwrap();
        let stack = IgnoreStack::new(&[]).with_dir(std::os::fd::AsFd::as_fd(&dir), "");
        assert_eq!(stack.ignored(&v.path, v.dir), v.ignored, "{:?} {:?} {}", v.rules, v.path, v.dir);
    }
    for v in vectors.score {
        let got = score_path(&v.path, &query_tokens(&v.query));
        assert_eq!(got, v.matches.then_some(v.score), "{:?} {:?}", v.query, v.path);
    }
    for (path, language) in vectors.language {
        assert_eq!(crate::files::language_hint(&path), language, "{path:?}");
    }
    for v in vectors.format {
        let (text, format) = decode_editable(&v.raw);
        assert_eq!((text, format.line_ending.as_str()), (v.text, v.ending.as_str()), "{:?}", v.raw);
        assert_eq!((format.bom, format.final_newline), (v.bom, v.final_newline), "{:?}", v.raw);
        assert_eq!(encode_editable("x\r\ny\nz", format), v.edited.into_bytes(), "{:?}", v.raw);
    }
}

#[test]
fn a_config_is_written_byte_for_byte_as_go_writes_it() {
    for case in vectors().written {
        let roots: Vec<crate::Root> =
            case.roots.into_iter().map(|root| crate::Root { name: root.name, path: root.path, access: root.access }).collect();
        let written = crate::service::initial_toml(&case.name, &roots).unwrap();
        assert_eq!(String::from_utf8(written).unwrap(), case.out);
    }
}

#[test]
fn files_are_valid_where_go_says_so() {
    for v in vectors().config {
        let tier = match v.tier {
            2 => Tier::Global,
            3 => Tier::Workspace,
            _ => Tier::Session,
        };
        let got = config::validate_config(tier, v.toml.as_bytes());
        assert_eq!(got.is_ok(), v.valid, "tier {} {:?}: {:?}", v.tier, v.toml, got.err());
    }
}

fn value(input: &PatchInput) -> Option<PatchValue> {
    let value = input.value.clone()?;
    let text = |v: &serde_json::Value| v.as_str().unwrap().to_owned();
    Some(match (input.kind.as_str(), value) {
        ("int", n) => PatchValue::Int(n.as_i64().unwrap()),
        ("tags", serde_json::Value::Array(pairs)) => {
            PatchValue::EnvTags(pairs.iter().map(|p| EnvTagRule { pattern: text(&p[0]), tag: text(&p[1]) }).collect())
        }
        (_, serde_json::Value::String(s)) => PatchValue::String(s),
        (_, serde_json::Value::Bool(b)) => PatchValue::Bool(b),
        (_, serde_json::Value::Array(items)) => PatchValue::Strings(items.iter().map(text).collect()),
        _ => panic!("unknown patch value"),
    })
}

#[test]
fn patches_write_the_bytes_go_writes() {
    for v in vectors().patch {
        let patches: Vec<Patch> = v.patches.unwrap_or_default().iter().map(|p| Patch { key: p.key.clone(), value: value(p) }).collect();
        let got = config::patch_toml(v.toml.as_bytes(), &patches);
        assert_eq!(got.is_ok(), v.ok, "{:?}", v.toml);
        if let Ok(out) = got {
            assert_eq!(String::from_utf8_lossy(&out), v.out, "{:?}", v.toml);
        }
    }
}

#[test]
fn faults_are_reported_where_go_reports_them() {
    let mut differ = Vec::new();
    for v in vectors().config.into_iter().filter(|v| !v.valid) {
        let tier = match v.tier {
            2 => Tier::Global,
            3 => Tier::Workspace,
            _ => Tier::Session,
        };
        let err = config::validate_config(tier, v.toml.as_bytes()).err().unwrap();
        let (line, column) = err.position.unwrap_or_default();
        let key = err.key.unwrap_or_default();
        if (line, column, &key) != (v.line, v.column, &v.key) {
            differ.push(format!("{} {:?}: rust {key} {line}:{column}, go {} {}:{}", v.tier, v.toml, v.key, v.line, v.column));
        }
    }
    // Where the two TOML readers still disagree: the key or a column, never whether it is valid.
    let known = [
        r#"3 "roots = [{name = \"a\", path = 1}]": rust roots.path 1:30, go roots 1:30"#,
        r#"3 "policy.nope.deeper = 1": rust policy.nope 1:8, go policy.nope.deeper 1:1"#,
        r#"3 "name = \"a\"\nname = \"b\"": rust  2:1, go name 2:1"#,
        r#"3 "[policy]\n[policy]": rust  2:1, go policy 2:2"#,
        r#"3 "name = \"unterminated": rust  1:21, go  1:20"#,
    ];
    assert_eq!(differ, known, "{}", differ.join("\n"));
}
