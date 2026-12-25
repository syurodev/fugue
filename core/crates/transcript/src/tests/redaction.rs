//! What only decoding shows is masked too: the Go host's `TestRedactorRunsOnDecodedFields` and
//! `TestEscapedSecretStraddlingTheCutIsMasked`, and the other fields the host decodes. A stored text
//! reaches the builder with its plain values masked already; each case hides one behind a JSON escape
//! or a terminal code.

use std::borrow::Cow;

use serde_json::Value;

use crate::detail::{build_detail, Detail, DetailSource, PREVIEW_BYTES};
use crate::item::Kind;
use crate::row::RowItem;
use crate::view::Redactor;

/// Two values: a plain one, and one with a quote in it, which a JSON text writes escaped.
const SECRETS: [&str; 2] = ["SECRET-TOKEN", r#"p@ss"word"#];

struct Known;

impl Redactor for Known {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if SECRETS.iter().any(|secret| text.contains(secret)) {
            SECRETS.iter().fold(text.to_string(), |text, secret| text.replace(secret, "[masked]")).into()
        } else {
            text.into()
        }
    }
}

fn open_with(redactor: &dyn Redactor, full: bool, tool: &str, status: &str, text: &str, input: &str) -> Detail {
    let mut item = RowItem { id: "i1".into(), turn_id: "t1".into(), kind: Kind::ToolCall, ..RowItem::default() };
    item.meta.tool = tool.into();
    item.meta.status = status.into();
    item.view.text = text.into();
    item.view.input = input.into();
    let source = DetailSource {
        item: &item,
        vendor: "claude",
        text: text.as_bytes(),
        input: input.as_bytes(),
        full,
        now: None,
        redactor: Some(redactor),
        budget: 0,
    };
    build_detail(&source).unwrap()
}

fn open(tool: &str, status: &str, text: &str, input: &str) -> Detail {
    open_with(&Known, true, tool, status, text, input)
}

fn strings<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => found.push(text),
        Value::Array(elements) => elements.iter().for_each(|element| strings(element, found)),
        Value::Object(members) => members.values().for_each(|member| strings(member, found)),
        _ => {}
    }
}

/// No string of the detail holds a secret, and no copy of a table holds one in its escaped form.
fn assert_masked(name: &str, detail: &Detail) {
    let value = serde_json::to_value(detail).unwrap();
    let mut found = Vec::new();
    strings(&value, &mut found);
    for secret in SECRETS {
        assert!(!found.iter().any(|text| text.contains(secret)), "{name}: a secret reached the detail: {value}");
    }
    if let Some(table) = &detail.table {
        assert!(!table.csv.contains("p@ss") && !table.json.contains("p@ss"), "{name}: a copy leaks");
    }
}

/// `SECRET-TOKEN` as a JSON text may write it.
const ESCAPED_TOKEN: &str = r"SE\u0043RET-TOKEN";
/// `p@ss"word` as a JSON text writes it.
const ESCAPED_QUOTE: &str = r#"p@ss\"word"#;

#[test]
fn decoded_fields_are_masked() {
    let jira = format!(
        r#"{{"key":"FUG-7","fields":{{"summary":"{ESCAPED_QUOTE}","status":{{"name":"{ESCAPED_TOKEN}","statusCategory":{{"key":"indeterminate"}}}}}}}}"#
    );
    let failure = format!(r#"{{"error":{{"message":"{ESCAPED_QUOTE}","code":"{ESCAPED_TOKEN}","details":{{"k":"{ESCAPED_QUOTE}"}}}}}}"#);
    let table = format!(r#"[{{"{ESCAPED_TOKEN}":"{ESCAPED_QUOTE}"}}]"#);
    let command = format!(r#"{{"command":"echo {ESCAPED_QUOTE}"}}"#);
    let ansi = "\u{1b}[31mSECRET-\u{1b}[0mTOKEN";
    for (name, tool, status, text, input) in [
        ("jira", "mcp__atlassian__getJiraIssue", "succeeded", jira.as_str(), ""),
        ("mcp error", "mcp__db__query", "failed", failure.as_str(), ""),
        ("table", "mcp__db__query", "succeeded", table.as_str(), ""),
        ("terminal", "Bash", "failed", ansi, command.as_str()),
    ] {
        assert_masked(name, &open(tool, status, text, input));
    }
}

#[test]
fn a_masked_output_keeps_no_spans() {
    let detail = open("Bash", "failed", "\u{1b}[31mSECRET-\u{1b}[0mTOKEN", r#"{"command":"true"}"#);
    assert_masked("ansi", &detail);
    let terminal = detail.terminal.unwrap();
    assert!(terminal.output.contains("[masked]") && terminal.spans.is_empty());
}

#[test]
fn a_title_from_a_tool_name_is_masked() {
    let detail = open("mcp__SECRET-TOKEN__rows", "succeeded", r#"[{"a":1}]"#, "");
    assert_masked("title", &detail);
    assert_eq!(detail.title, "[masked].rows");
}

#[test]
fn a_fetched_address_is_masked() {
    let input = format!(r#"{{"url":"https://e.co/?k={ESCAPED_TOKEN}"}}"#);
    let detail = open("WebFetch", "succeeded", "a page", &input);
    assert_masked("fetched", &detail);
    assert_eq!(detail.fetched.unwrap().url, "https://e.co/?k=[masked]");
}

#[test]
fn the_path_of_a_diff_without_headers_is_masked() {
    let input = format!(r#"{{"file_path":"a/{ESCAPED_QUOTE}.go"}}"#);
    let detail = open("Edit", "succeeded", "+x\n-y\n", &input);
    assert_masked("diff", &detail);
    assert_eq!(detail.diff.unwrap().files[0].path, "a/[masked].go");
}

/// A value that the stored text writes with JSON escapes is masked after decoding, before the cut can
/// split it.
#[test]
fn an_escaped_secret_across_the_cut_is_masked() {
    struct Straddling;
    impl Redactor for Straddling {
        fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
            text.replace("S3cr3t-Value&<x>-12345", "[masked]").into()
        }
    }
    const STORED: &str = r"S3cr3t-Value\u0026\u003cx\u003e-12345";
    for pad in [PREVIEW_BYTES - 14, PREVIEW_BYTES - 3, PREVIEW_BYTES - 30] {
        let lead = "m".repeat(pad);
        let failure = format!(r#"{{"error":{{"message":"{lead}{STORED}","details":"{lead}{STORED}"}}}}"#);
        let command = format!(r#"{{"command":"{lead}{STORED}"}}"#);
        for (tool, status, text, input) in [("mcp__db__query", "failed", failure.as_str(), ""), ("Bash", "succeeded", "done", &command)] {
            let detail = open_with(&Straddling, false, tool, status, text, input);
            let shown = match (&detail.mcp_error, &detail.terminal) {
                (Some(body), _) => vec![&body.error.message, &body.error.details],
                (None, Some(body)) => vec![&body.command],
                (None, None) => panic!("{tool}: no body to check"),
            };
            for field in shown {
                assert!(!field.contains("S3cr3t"), "pad {pad}: {tool} leaks");
            }
        }
    }
}

/// The decoded fields pass the redactor twice: at decode time, before any cut, and once more after
/// it. A redactor that masks one value in each pass shows that both happen.
#[test]
fn decoded_fields_are_redacted_before_and_after_the_cut() {
    struct OnePerPass;
    impl Redactor for OnePerPass {
        fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
            text.replacen("SECRET-TOKEN", "[masked]", 1).into()
        }
    }
    let twice = format!("{ESCAPED_TOKEN} {ESCAPED_TOKEN}");
    let jira =
        format!(r#"{{"key":"FUG-7","fields":{{"summary":"{twice}","status":{{"name":"{twice}","statusCategory":{{"key":"done"}}}}}}}}"#);
    let failure = format!(r#"{{"error":{{"message":"{twice}","code":"{twice}","details":"{twice}"}}}}"#);
    let command = format!(r#"{{"command":"{twice}"}}"#);
    for (tool, status, text, input) in [
        ("mcp__atlassian__getJiraIssue", "succeeded", jira.as_str(), ""),
        ("mcp__db__query", "failed", failure.as_str(), ""),
        ("Bash", "succeeded", "done", command.as_str()),
    ] {
        let detail = open_with(&OnePerPass, true, tool, status, text, input);
        let body = (detail.jira.is_some(), detail.mcp_error.is_some(), detail.terminal.is_some());
        assert_eq!(body, (tool.ends_with("getJiraIssue"), tool == "mcp__db__query", tool == "Bash"), "{tool}: wrong body");
        if let Some(body) = &detail.jira {
            assert_eq!(body.card.title, "[masked] [masked]");
            assert_eq!(body.card.status_name, "[masked] [masked]");
        }
        if let Some(body) = &detail.mcp_error {
            for field in [&body.error.code, &body.error.message, &body.error.details] {
                assert_eq!(field, "[masked] [masked]");
            }
        }
        if let Some(body) = &detail.terminal {
            assert_eq!(body.command, "[masked] [masked]");
        }
    }
}
